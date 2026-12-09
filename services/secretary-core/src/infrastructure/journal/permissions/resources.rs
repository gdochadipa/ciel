use super::*;
impl JournalPermissions {
    pub(super) async fn register(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        definition: ResourceDefinition,
        now: i64,
    ) -> Result<Value, CoreError> {
        definition.validate()?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT resource_id FROM permission_resources WHERE physical_id=?")
                .bind(&definition.physical_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|_| storage())?;
        let alias: Option<String> =
            sqlx::query_scalar("SELECT physical_id FROM permission_resources WHERE alias=?")
                .bind(&definition.alias)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|_| storage())?;
        if alias.is_some_and(|physical| physical != definition.physical_id) {
            return Err(CoreError(ErrorKind::Conflict, "permission_alias_conflict"));
        }
        let mut epoch = 0;
        let id = if let Some(id) = existing {
            let previous = resource(tx, &id, &self.binding).await?;
            epoch = previous.epoch;
            if previous.definition.principal != definition.principal {
                self.revoke(tx, &id, now).await?;
                epoch = epoch.checked_add(1).ok_or_else(storage)?;
            }
            id
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let binding_digest = request_digest(
            "ciel.permission.resource.v1",
            &json!({"binding":self.binding,"physical_id":definition.physical_id,"principal":definition.principal}),
        );
        sqlx::query("INSERT INTO permission_resources
                VALUES(?,?,?,?,?,?,?)
                ON CONFLICT(resource_id)
                DO UPDATE SET principal=excluded.principal,alias=excluded.alias,epoch=excluded.epoch,binding_digest=excluded.binding_digest,definition=excluded.definition")
            .bind(&id).bind(&definition.physical_id).bind(&definition.principal).bind(&definition.alias).bind(epoch).bind(&binding_digest).bind(encode(&definition)?).execute(&mut **tx).await.map_err(|_|storage())?;
        audit(tx, &id, "permission_resource_registered", now).await?;
        Ok(json!(Resource {
            resource_id: id,
            definition,
            epoch,
            binding_digest
        }))
    }
    pub(super) async fn inspect(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        id: &str,
        now: i64,
    ) -> Result<Value, CoreError> {
        let current = resource(tx, id, &self.binding).await?;
        let grant = head(tx, id).await?;
        let status = match &grant {
            Some(grant)
                if grant.resource.epoch != current.epoch
                    || grant.resource.binding_digest != current.binding_digest =>
            {
                "revoked"
            }
            Some(grant) if now < grant.starts_at => "clock_invalid",
            Some(grant) if now >= grant.expires_at => "expired",
            Some(_) => "active",
            None if current.epoch > 0 => "revoked",
            None => "not_granted",
        };
        Ok(json!({"resource":current,"status":status,"grant":grant,"execution_ready":false}))
    }
    pub(super) async fn revoke(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        id: &str,
        now: i64,
    ) -> Result<Value, CoreError> {
        let current = resource(tx, id, &self.binding).await?;
        let epoch = current.epoch.checked_add(1).ok_or_else(storage)?;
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
        sqlx::query("UPDATE permission_proposals SET state='cancelled',resolved_at=? WHERE resource_id=? AND state='pending'").bind(now).bind(id).execute(&mut **tx).await.map_err(|_|storage())?;
        audit(tx, id, "permission_revoked", now).await?;
        Ok(json!({"resource_id":id,"epoch":epoch,"status":"revoked"}))
    }
}
