use super::*;

pub(super) async fn replay_proposal(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    digest: &str,
) -> Result<Option<Proposal>, CoreError> {
    let existing: Option<String> =
        sqlx::query_scalar("SELECT request_digest FROM permission_proposals WHERE proposal_id=?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| storage())?;
    match existing {
        Some(existing) if existing != digest => Err(conflict()),
        Some(_) => proposal(tx, id).await.map(|(proposal, _)| Some(proposal)),
        None => Ok(None),
    }
}
pub(super) async fn history(
    tx: &mut Transaction<'_, Sqlite>,
    route: &PrivateRoute,
) -> Result<ProposalHistory, CoreError> {
    let key = route.key();
    let pending: Option<String> = sqlx::query_scalar(
        "SELECT proposal_id FROM permission_proposals WHERE conversation_key=? AND state='pending'",
    )
    .bind(&key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| storage())?;
    let pending = match pending {
        Some(id) => Some(proposal(tx, &id).await?.0),
        None => None,
    };
    let has_predecessor = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM permission_proposals WHERE conversation_key=?)",
    )
    .bind(&key)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| storage())?;
    let next_sequence = sqlx::query_scalar(
        "SELECT COALESCE(MAX(sequence),0)+1 FROM permission_proposals WHERE conversation_key=?",
    )
    .bind(&key)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| storage())?;
    Ok(ProposalHistory {
        pending,
        has_predecessor,
        next_sequence,
    })
}
pub(super) async fn resolve(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    state: ProposalState,
    now: i64,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE permission_proposals SET state=?,resolved_at=? WHERE proposal_id=? AND state='pending'")
        .bind(state.as_str()).bind(now).bind(id).execute(&mut **tx).await.map_err(|_| storage())?;
    Ok(())
}
pub(super) async fn save_proposal(
    tx: &mut Transaction<'_, Sqlite>,
    proposed: &Proposal,
    sequence: i64,
    now: i64,
) -> Result<(), CoreError> {
    sqlx::query("INSERT INTO permission_proposals VALUES(?,?,?,?,?,?,?,'pending',NULL)")
        .bind(&proposed.proposal_id)
        .bind(&proposed.resource.resource_id)
        .bind(proposed.request.route.key())
        .bind(sequence)
        .bind(request_digest(
            "ciel.permission.propose.v1",
            &proposed.request,
        ))
        .bind(&proposed.proposal_digest)
        .bind(encode(proposed)?)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    audit(tx, &proposed.proposal_id, "permission_proposed", now).await?;
    Ok(())
}
pub(super) async fn replay_delivery(
    tx: &mut Transaction<'_, Sqlite>,
    delivery: &DeliveryReceipt,
) -> Result<bool, CoreError> {
    let body = encode(delivery)?;
    let existing: Option<String> =
        sqlx::query_scalar("SELECT body FROM permission_deliveries WHERE delivery_id=?")
            .bind(&delivery.delivery_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| storage())?;
    match existing {
        Some(existing) if existing != body => Err(conflict()),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}
pub(super) async fn delivery_count(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<i64, CoreError> {
    sqlx::query_scalar("SELECT COUNT(*) FROM permission_deliveries WHERE proposal_id=?")
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| storage())
}
pub(super) async fn save_delivery(
    tx: &mut Transaction<'_, Sqlite>,
    delivery: &DeliveryReceipt,
) -> Result<(), CoreError> {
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
        .bind(encode(delivery)?)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    Ok(())
}
