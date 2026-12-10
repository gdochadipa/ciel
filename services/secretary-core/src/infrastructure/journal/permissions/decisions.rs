use super::*;

pub(super) async fn replay_decision(
    tx: &mut Transaction<'_, Sqlite>,
    inbound: &str,
    digest: &str,
) -> Result<Option<DecisionReceipt>, CoreError> {
    let existing = sqlx::query(
            "SELECT request_digest,body_digest,body FROM permission_decision_receipts WHERE inbound_key=?",
        )
        .bind(inbound)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?;
    if let Some(existing) = existing {
        if existing.get::<String, _>("request_digest") != digest {
            return Err(conflict());
        }
        let receipt: DecisionReceipt = decode(existing.get("body"))?;
        if request_digest("ciel.permission.receipt.v1", &receipt)
            != existing.get::<String, _>("body_digest")
        {
            return Err(storage());
        }
        return Ok(Some(receipt));
    }
    Ok(None)
}
pub(super) async fn reply_evidence(
    tx: &mut Transaction<'_, Sqlite>,
    reply: &OwnerReply,
) -> Result<ReplyEvidence, CoreError> {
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
    let sent_deliveries = read_deliveries(tx, &proposed, true).await?;
    Ok(ReplyEvidence {
        proposal: proposed,
        state,
        sent_deliveries,
    })
}
pub(super) async fn read_deliveries(
    tx: &mut Transaction<'_, Sqlite>,
    proposed: &Proposal,
    sent_only: bool,
) -> Result<Vec<DeliveryReceipt>, CoreError> {
    let query = if sent_only {
        "SELECT * FROM permission_deliveries WHERE proposal_id=? AND state='sent' ORDER BY delivery_id LIMIT ?"
    } else {
        "SELECT * FROM permission_deliveries WHERE proposal_id=? ORDER BY delivery_id LIMIT ?"
    };
    let rows = sqlx::query(query)
        .bind(&proposed.proposal_id)
        .bind(MAX_DELIVERIES + 1)
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| storage())?;
    if rows.len() > MAX_DELIVERIES as usize {
        return Err(storage());
    }
    rows.into_iter()
        .map(|row| {
            let delivered: DeliveryReceipt = decode(row.get("body"))?;
            delivered.validate().map_err(|_| storage())?;
            let state: DeliveryState = serde_json::from_value(json!(row.get::<String, _>("state")))
                .map_err(|_| storage())?;
            if !delivered.matches(proposed)
                || delivered.state != state
                || delivered.delivery_id != row.get::<String, _>("delivery_id")
                || delivered.message_id != row.get::<Option<String>, _>("message_id")
                || delivered.route.key() != row.get::<String, _>("conversation_key")
            {
                return Err(storage());
            }
            Ok(delivered)
        })
        .collect()
}

pub(super) async fn save_decision(
    tx: &mut Transaction<'_, Sqlite>,
    receipt: &DecisionReceipt,
    inbound_key: &str,
    grant: Option<&Grant>,
    resolution: Option<ProposalState>,
    now: i64,
) -> Result<(), CoreError> {
    if let Some(grant) = grant {
        sqlx::query("INSERT INTO permission_grants VALUES(?,?,?,?,?,?,?)")
            .bind(&grant.grant_id)
            .bind(&grant.resource.resource_id)
            .bind(&grant.source_receipt_id)
            .bind(request_digest("ciel.permission.grant.v1", grant))
            .bind(grant.starts_at)
            .bind(grant.expires_at)
            .bind(encode(grant)?)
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
        .bind(inbound_key)
        .bind(&receipt.request_digest)
        .bind(request_digest("ciel.permission.receipt.v1", receipt))
        .bind(&receipt.grant_id)
        .bind(encode(receipt)?)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    if let Some(state) = resolution {
        proposals::resolve(tx, &receipt.proposal_id, state, now).await?;
    }
    audit(tx, &receipt.receipt_id, "permission_decision_recorded", now).await?;
    Ok(())
}
