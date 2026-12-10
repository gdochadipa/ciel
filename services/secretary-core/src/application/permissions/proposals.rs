use super::*;
use crate::domain::permission::{request_digest, DeliveryReceipt, ProposalRequest};
use serde_json::json;

impl PermissionAuthority {
    pub(super) async fn prepare_delivery(
        &self,
        transaction: &mut dyn PermissionTransaction,
        id: &str,
        now: i64,
    ) -> Result<Value, CoreError> {
        let (proposal, state) = transaction.proposal(id).await?;
        let deliveries = transaction.delivery_history(&proposal).await?;
        if !deliveries.is_empty() {
            return Ok(json!({"claimed":false}));
        }
        let prepared = proposal.delivery_preparation(state, now)?;
        transaction
            .persist(PermissionUpdate::Delivered(&prepared), now)
            .await?;
        Ok(json!({"claimed":true,"delivery":prepared}))
    }

    pub(super) async fn inspect_proposal(
        &self,
        transaction: &mut dyn PermissionTransaction,
        id: &str,
    ) -> Result<Value, CoreError> {
        let (proposal, state) = transaction.proposal(id).await?;
        let deliveries = transaction.delivery_history(&proposal).await?;
        Ok(json!({"proposal":proposal,"state":state,"deliveries":deliveries}))
    }

    pub(super) async fn propose(
        &self,
        transaction: &mut dyn PermissionTransaction,
        mut request: ProposalRequest,
        now: i64,
    ) -> Result<Value, CoreError> {
        request.prepare(now, &self.timezone)?;
        let digest = request_digest("ciel.permission.propose.v1", &request);
        if let Some(proposal) = transaction
            .replay_proposal(&request.request_id, &digest)
            .await?
        {
            return Ok(json!(proposal));
        }
        let resource = transaction.resource(&request.resource_id).await?;
        let previous = transaction.head(&request.resource_id).await?;
        let history = transaction.proposal_history(&request.route).await?;
        let replace_pending = request.replace_pending;
        let proposal = request.preview(
            self.ledger.binding(),
            resource,
            previous.as_ref(),
            now,
            &self.timezone,
            history.has_predecessor,
        )?;
        let previous_resolution = history
            .pending
            .as_ref()
            .map(|pending| {
                pending
                    .replacement(replace_pending, now)
                    .map(|state| (pending.proposal_id.as_str(), state))
            })
            .transpose()?;
        transaction
            .persist(
                PermissionUpdate::Proposed {
                    proposal: &proposal,
                    sequence: history.next_sequence,
                    previous_resolution,
                },
                now,
            )
            .await?;
        Ok(json!(proposal))
    }

    pub(super) async fn delivery(
        &self,
        transaction: &mut dyn PermissionTransaction,
        delivery: DeliveryReceipt,
        now: i64,
    ) -> Result<Value, CoreError> {
        delivery.validate()?;
        if transaction.replay_delivery(&delivery).await? {
            return Ok(json!(delivery));
        }
        DeliveryReceipt::check_capacity(transaction.delivery_count(&delivery.proposal_id).await?)?;
        let (proposal, state) = transaction.proposal(&delivery.proposal_id).await?;
        delivery.authorize(&proposal, state)?;
        transaction
            .persist(PermissionUpdate::Delivered(&delivery), now)
            .await?;
        Ok(json!(delivery))
    }
}
