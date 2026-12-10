use super::*;
use crate::domain::permission::{
    request_digest, DecisionContext, DecisionOutcome, DecisionReceipt, OwnerReply,
};
use serde_json::json;

impl PermissionAuthority {
    pub(super) async fn decide(
        &self,
        transaction: &mut dyn PermissionTransaction,
        reply: OwnerReply,
        now: i64,
    ) -> Result<Value, CoreError> {
        let decision = reply.decision(self.ledger.binding())?;
        let inbound = reply.identity();
        let digest = request_digest("ciel.permission.reply.v1", &reply);
        if let Some(receipt) = transaction.replay_decision(&inbound, &digest).await? {
            return Ok(json!(receipt));
        }
        let evidence = transaction.reply_evidence(&reply).await?;
        let resource = transaction
            .resource(&evidence.proposal.resource.resource_id)
            .await?;
        let head = transaction.head(&resource.resource_id).await?;
        let outcome = evidence.proposal.decide(DecisionContext {
            state: evidence.state,
            resource: &resource,
            current_head: head.as_ref().map(|grant| grant.grant_id.as_str()),
            decision,
            correlated: evidence
                .proposal
                .correlates(&reply, &evidence.sent_deliveries),
            now,
        })?;
        let mut receipt = DecisionReceipt {
            receipt_id: uuid::Uuid::new_v4().to_string(),
            proposal_id: evidence.proposal.proposal_id.clone(),
            request_digest: digest,
            decision,
            outcome,
            grant_id: None,
            committed_at: now,
        };
        let grant = if outcome == DecisionOutcome::Accepted {
            Some(evidence.proposal.accepted_grant(
                resource,
                &receipt.receipt_id,
                uuid::Uuid::new_v4().to_string(),
                now,
            )?)
        } else {
            None
        };
        receipt.grant_id = grant.as_ref().map(|grant| grant.grant_id.clone());
        transaction
            .persist(
                PermissionUpdate::Decided {
                    receipt: &receipt,
                    inbound_key: &inbound,
                    grant: grant.as_ref(),
                    resolution: outcome.resolved_state(),
                },
                now,
            )
            .await?;
        Ok(json!(receipt))
    }
}
