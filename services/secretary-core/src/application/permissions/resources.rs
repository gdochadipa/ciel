use super::*;
use crate::domain::permission::ResourceDefinition;
use serde_json::json;

impl PermissionAuthority {
    pub(super) async fn register(
        &self,
        transaction: &mut dyn PermissionTransaction,
        definition: ResourceDefinition,
        now: i64,
    ) -> Result<Value, CoreError> {
        definition.validate()?;
        let previous = transaction.find_resource(&definition.physical_id).await?;
        let alias = transaction.alias_physical(&definition.alias).await?;
        let (resource, revoked_previous) = definition.register(
            self.ledger.binding(),
            previous,
            alias.as_deref(),
            uuid::Uuid::new_v4().to_string(),
        )?;
        transaction
            .persist(
                PermissionUpdate::Registered {
                    resource: &resource,
                    revoked_previous,
                },
                now,
            )
            .await?;
        Ok(json!(resource))
    }

    pub(super) async fn inspect(
        &self,
        transaction: &mut dyn PermissionTransaction,
        id: &str,
        now: i64,
    ) -> Result<Value, CoreError> {
        let resource = transaction.resource(id).await?;
        let grant = transaction.head(id).await?;
        let status = resource.consent_status(grant.as_ref(), now);
        Ok(json!({"resource":resource,"status":status,"grant":grant,"execution_ready":false}))
    }

    pub(super) async fn revoke(
        &self,
        transaction: &mut dyn PermissionTransaction,
        id: &str,
        now: i64,
    ) -> Result<Value, CoreError> {
        let resource = transaction.resource(id).await?;
        let epoch = resource.next_epoch()?;
        transaction
            .persist(
                PermissionUpdate::Revoked {
                    resource_id: id,
                    epoch,
                },
                now,
            )
            .await?;
        Ok(json!({"resource_id":id,"epoch":epoch,"status":"revoked"}))
    }
}
