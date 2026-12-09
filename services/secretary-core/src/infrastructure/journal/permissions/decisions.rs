use super::*;
impl JournalPermissions {
    pub(super) async fn decide(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        reply: OwnerReply,
        now: i64,
    ) -> Result<Value, CoreError> {
        let decision = reply.decision(&self.binding)?;
        let inbound = reply.identity();
        let request_hash = request_digest("ciel.permission.reply.v1", &reply);
        let existing = sqlx::query(
            "SELECT request_digest,body_digest,body FROM permission_decision_receipts WHERE inbound_key=?",
        )
        .bind(&inbound)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?;
        if let Some(existing) = existing {
            if existing.get::<String, _>("request_digest") != request_hash {
                return Err(conflict());
            }
            let receipt: DecisionReceipt = decode(existing.get("body"))?;
            if request_digest("ciel.permission.receipt.v1", &receipt)
                != existing.get::<String, _>("body_digest")
            {
                return Err(storage());
            }
            return Ok(json!(receipt));
        }
        let (proposed, state, correlated) = self.correlate(tx, &reply).await?;
        let current = resource(tx, &proposed.resource.resource_id, &self.binding).await?;
        let current_head = head(tx, &current.resource_id).await?.map(|g| g.grant_id);
        let outcome = proposed.decide(DecisionContext {
            state,
            resource: &current,
            current_head: current_head.as_deref(),
            decision,
            correlated,
            now,
        })?;
        let mut receipt = DecisionReceipt {
            receipt_id: uuid::Uuid::new_v4().to_string(),
            proposal_id: proposed.proposal_id.clone(),
            request_digest: request_hash.clone(),
            decision,
            outcome,
            grant_id: None,
            committed_at: now,
        };
        if outcome == DecisionOutcome::Accepted {
            let grant = Grant {
                grant_id: uuid::Uuid::new_v4().to_string(),
                resource: current,
                source_receipt_id: receipt.receipt_id.clone(),
                scope: proposed.request.scope.clone(),
                scope_digest: proposed.scope_digest.clone(),
                renewed_from: if proposed.request.renew {
                    proposed.expected_head.clone()
                } else {
                    None
                },
                starts_at: now,
                expires_at: grant_expiry(now, &proposed.timezone)?,
                calendar_months: GRANT_MONTHS,
                timezone: proposed.timezone.clone(),
            };
            receipt.grant_id = Some(grant.grant_id.clone());
            sqlx::query("INSERT INTO permission_grants VALUES(?,?,?,?,?,?,?)")
                .bind(&grant.grant_id)
                .bind(&grant.resource.resource_id)
                .bind(&grant.source_receipt_id)
                .bind(request_digest("ciel.permission.grant.v1", &grant))
                .bind(grant.starts_at)
                .bind(grant.expires_at)
                .bind(encode(&grant)?)
                .execute(&mut **tx)
                .await
                .map_err(|_| storage())?;
            sqlx::query(
                "INSERT INTO permission_heads VALUES(?,?)
                ON CONFLICT(resource_id)
                DO UPDATE SET grant_id=excluded.grant_id",
            )
            .bind(&grant.resource.resource_id)
            .bind(&grant.grant_id)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        }
        sqlx::query("INSERT INTO permission_decision_receipts VALUES(?,?,?,?,?,?,?)")
            .bind(&receipt.receipt_id)
            .bind(&receipt.proposal_id)
            .bind(inbound)
            .bind(request_hash)
            .bind(request_digest("ciel.permission.receipt.v1", &receipt))
            .bind(&receipt.grant_id)
            .bind(encode(&receipt)?)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        let resolved = outcome.resolved_state();
        if let Some(resolved) = resolved {
            sqlx::query(
                "UPDATE permission_proposals SET state=?,resolved_at=?
                WHERE proposal_id=?
                AND state='pending'",
            )
            .bind(resolved.as_str())
            .bind(now)
            .bind(&proposed.proposal_id)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        }
        audit(tx, &receipt.receipt_id, "permission_decision_recorded", now).await?;
        Ok(json!(receipt))
    }
    async fn correlate(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        reply: &OwnerReply,
    ) -> Result<(Proposal, ProposalState, bool), CoreError> {
        let route_key = reply.route.key();
        let id: Option<String> = if let Some(message) = &reply.reply_to {
            sqlx::query_scalar(
                "SELECT proposal_id
                FROM permission_deliveries
                WHERE conversation_key=?
                AND message_id=?
                AND state='sent'",
            )
            .bind(&route_key)
            .bind(message)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| storage())?
        } else {
            sqlx::query_scalar(
                "SELECT proposal_id
                FROM permission_proposals
                WHERE conversation_key=?
                AND state='pending'",
            )
            .bind(&route_key)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| storage())?
        };
        let id = id.ok_or(CoreError(
            ErrorKind::NotFound,
            "permission_proposal_not_found",
        ))?;
        let (proposed, state) = proposal(tx, &id).await?;
        let deliveries = sqlx::query(
            "SELECT * FROM permission_deliveries WHERE proposal_id=? AND state='sent' LIMIT ?",
        )
        .bind(&id)
        .bind(MAX_DELIVERIES + 1)
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| storage())?;
        if deliveries.len() > MAX_DELIVERIES as usize {
            return Err(storage());
        }
        let mut known_sent = false;
        for row in deliveries {
            let delivered: DeliveryReceipt = decode(row.get("body"))?;
            if delivered.proposal_id != id
                || delivered.state != DeliveryState::Sent
                || delivered.route != proposed.request.route
                || delivered.scope_digest != proposed.scope_digest
                || delivered.proposal_digest != proposed.proposal_digest
                || delivered.message_id.as_ref().is_none_or(|s| s.is_empty())
                || delivered.message_id != row.get::<Option<String>, _>("message_id")
                || delivered.route.key() != row.get::<String, _>("conversation_key")
            {
                return Err(storage());
            }
            if reply.reply_to.is_none() || reply.reply_to == delivered.message_id {
                known_sent = true;
            }
        }
        let correlated = known_sent
            && proposed.request.route == reply.route
            && (reply.reply_to.is_some() || !proposed.requires_reply);
        Ok((proposed, state, correlated))
    }
}
