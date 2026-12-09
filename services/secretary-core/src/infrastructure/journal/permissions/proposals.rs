use super::*;
impl JournalPermissions {
    pub(super) async fn propose(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        mut request: ProposalRequest,
        now: i64,
        timezone: &str,
    ) -> Result<Value, CoreError> {
        request.route.validate()?;
        request.scope.validate()?;
        request.scope.canonicalize();
        if !crate::domain::write_model::valid_id(&request.request_id)
            || !crate::domain::write_model::valid_id(&request.resource_id)
        {
            return Err(invalid());
        }
        grant_expiry(now, timezone)?;
        let request_hash = request_digest("ciel.permission.propose.v1", &request);
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT request_digest FROM permission_proposals WHERE proposal_id=?",
        )
        .bind(&request.request_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?;
        if let Some(existing) = existing {
            if existing != request_hash {
                return Err(conflict());
            }
            return Ok(json!(proposal(tx, &request.request_id).await?.0));
        }
        let current = resource(tx, &request.resource_id, &self.binding).await?;
        let previous = head(tx, &request.resource_id).await?;
        let scope_hash = scope_digest(&self.binding, &current, &request.scope);
        if request.renew
            && previous.as_ref().is_none_or(|grant| {
                grant.resource.epoch != current.epoch || grant.scope_digest != scope_hash
            })
        {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_renewal_scope_mismatch",
            ));
        }
        let route_key = request.route.key();
        sqlx::query(
            "UPDATE permission_proposals
                SET state='expired',resolved_at=?
                WHERE conversation_key=?
                AND state='pending'
                AND json_extract(body,'$.expires_at')<=?",
        )
        .bind(now)
        .bind(&route_key)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
        let pending: Option<String> = sqlx::query_scalar(
            "SELECT proposal_id
                FROM permission_proposals
                WHERE conversation_key=?
                AND state='pending'",
        )
        .bind(&route_key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?;
        if pending.is_some() && !request.replace_pending {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_proposal_pending",
            ));
        }
        if let Some(pending) = pending {
            sqlx::query(
                "UPDATE permission_proposals SET state='cancelled',resolved_at=?
                 WHERE proposal_id=?",
            )
            .bind(now)
            .bind(&pending)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        }
        let requires_reply: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM permission_proposals WHERE conversation_key=?)",
        )
        .bind(&route_key)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| storage())?;
        let sequence: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence),0)+1 FROM permission_proposals WHERE conversation_key=?",
        )
        .bind(&route_key)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| storage())?;
        let mut proposed = Proposal {
            timezone: timezone.into(),
            proposal_id: request.request_id.clone(),
            resource: current,
            request,
            scope_digest: scope_hash,
            proposal_digest: String::new(),
            created_at: now,
            expires_at: now.checked_add(PROPOSAL_SECONDS).ok_or_else(invalid)?,
            expected_head: previous.map(|g| g.grant_id),
            requires_reply,
        };
        proposed.proposal_digest = proposed.seal();
        sqlx::query("INSERT INTO permission_proposals VALUES(?,?,?,?,?,?,?,'pending',NULL)")
            .bind(&proposed.proposal_id)
            .bind(&proposed.resource.resource_id)
            .bind(route_key)
            .bind(sequence)
            .bind(request_hash)
            .bind(&proposed.proposal_digest)
            .bind(encode(&proposed)?)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        audit(tx, &proposed.proposal_id, "permission_proposed", now).await?;
        Ok(json!(proposed))
    }
    pub(super) async fn delivery(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        delivery: DeliveryReceipt,
    ) -> Result<Value, CoreError> {
        delivery.route.validate()?;
        if !crate::domain::write_model::valid_id(&delivery.delivery_id)
            || delivery
                .message_id
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 256 || s.chars().any(char::is_control))
            || (delivery.state == DeliveryState::Sent && delivery.message_id.is_none())
        {
            return Err(invalid());
        }
        let body = encode(&delivery)?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT body FROM permission_deliveries WHERE delivery_id=?")
                .bind(&delivery.delivery_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|_| storage())?;
        if let Some(existing) = existing {
            return if existing == body {
                Ok(json!(delivery))
            } else {
                Err(conflict())
            };
        }
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM permission_deliveries WHERE proposal_id=?")
                .bind(&delivery.proposal_id)
                .fetch_one(&mut **tx)
                .await
                .map_err(|_| storage())?;
        if count >= MAX_DELIVERIES {
            return Err(CoreError(ErrorKind::Conflict, "permission_delivery_limit"));
        }
        let (proposed, state) = proposal(tx, &delivery.proposal_id).await?;
        if state != ProposalState::Pending
            || delivery.route != proposed.request.route
            || delivery.scope_digest != proposed.scope_digest
            || delivery.proposal_digest != proposed.proposal_digest
        {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_delivery_mismatch",
            ));
        }
        let state = match delivery.state {
            DeliveryState::Sent => "sent",
            DeliveryState::Unknown => "unknown",
            DeliveryState::Failed => "failed",
        };
        sqlx::query("INSERT INTO permission_deliveries VALUES(?,?,?,?,?,?)")
            .bind(&delivery.delivery_id)
            .bind(&delivery.proposal_id)
            .bind(delivery.route.key())
            .bind(&delivery.message_id)
            .bind(state)
            .bind(body)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
        Ok(json!(delivery))
    }
}
