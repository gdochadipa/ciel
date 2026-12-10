use super::*;

pub(super) async fn find_resource(
    tx: &mut Transaction<'_, Sqlite>,
    physical: &str,
    binding: &PermissionBinding,
) -> Result<Option<Resource>, CoreError> {
    let id: Option<String> =
        sqlx::query_scalar("SELECT resource_id FROM permission_resources WHERE physical_id=?")
            .bind(physical)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| storage())?;
    match id {
        Some(id) => resource(tx, &id, binding).await.map(Some),
        None => Ok(None),
    }
}
pub(super) async fn alias_physical(
    tx: &mut Transaction<'_, Sqlite>,
    alias: &str,
) -> Result<Option<String>, CoreError> {
    sqlx::query_scalar("SELECT physical_id FROM permission_resources WHERE alias=?")
        .bind(alias)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())
}
pub(super) async fn save_resource(
    tx: &mut Transaction<'_, Sqlite>,
    resource: &Resource,
    now: i64,
) -> Result<(), CoreError> {
    sqlx::query(
        "INSERT INTO permission_resources
                VALUES(?,?,?,?,?,?,?)
                ON CONFLICT(resource_id)
                DO UPDATE SET principal=excluded.principal,
                    alias=excluded.alias,epoch=excluded.epoch,
                    binding_digest=excluded.binding_digest,definition=excluded.definition",
    )
    .bind(&resource.resource_id)
    .bind(&resource.definition.physical_id)
    .bind(&resource.definition.principal)
    .bind(&resource.definition.alias)
    .bind(resource.epoch)
    .bind(&resource.binding_digest)
    .bind(encode(&resource.definition)?)
    .execute(&mut **tx)
    .await
    .map_err(|_| storage())?;
    audit(
        tx,
        &resource.resource_id,
        "permission_resource_registered",
        now,
    )
    .await?;
    Ok(())
}
pub(super) async fn save_revocation(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    epoch: i64,
    now: i64,
) -> Result<(), CoreError> {
    sqlx::query("UPDATE permission_resources SET epoch=? WHERE resource_id=?")
        .bind(epoch)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    sqlx::query("DELETE FROM permission_heads WHERE resource_id=?")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    sqlx::query(
        "UPDATE permission_proposals SET state='cancelled',resolved_at=?
                WHERE resource_id=?
                AND state='pending'",
    )
    .bind(now)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(|_| storage())?;
    audit(tx, id, "permission_revoked", now).await?;
    Ok(())
}
