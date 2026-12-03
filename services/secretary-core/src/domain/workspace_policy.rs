//! Write policy data validation; only the protected loader can establish file authority.
use super::{registry::Registry, source_checks::ReadCheckScope};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WritePolicy {
    pub schema: String,
    pub readonly_binding: String,
    pub scope: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub registry: Registry,
}
impl WritePolicy {
    pub(crate) fn validate(
        &self,
        binding: &str,
        scope: &ReadCheckScope,
        readonly: &Registry,
        now: i64,
    ) -> Result<(), &'static str> {
        if self.schema != "ciel.workspace.write-policy.v1"
            || self.readonly_binding != binding
            || self.issued_at <= 0
            || self.issued_at > now
            || self.expires_at <= now
            || self.expires_at.saturating_sub(self.issued_at) > 30 * 86400
        {
            return Err("write_admission_invalid");
        }
        if self.scope != scope.key() {
            return Err("write_admission_scope");
        }
        self.registry
            .validate()
            .map_err(|_| "write_admission_registry")?;
        let mut read = self.registry.clone();
        for doc in &mut read.documents {
            doc.writable = false;
        }
        for sheet in &mut read.spreadsheets {
            sheet.create_tabs = false;
            for view in &mut sheet.views {
                view.writable_range = None;
                view.write_schema = None;
            }
        }
        read.validate_read_only()
            .map_err(|_| "write_admission_registry")?;
        if serde_json::to_value(&read).map_err(|_| "write_admission_registry")?
            != serde_json::to_value(readonly).map_err(|_| "write_admission_registry")?
        {
            return Err("write_admission_read_scope");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> (WritePolicy, ReadCheckScope, Registry) {
        let scope = ReadCheckScope::new(
            "owner".into(),
            "agent".into(),
            "deployment-1".into(),
            "synthetic@example.invalid".into(),
        )
        .unwrap();
        let readonly:Registry=serde_json::from_value(json!({"version":"v1","spreadsheets":[],"documents":[{"alias":"notes","id":"fixture-doc","readable":true,"writable":false}]})).unwrap();
        let mut registry = readonly.clone();
        registry.documents[0].writable = true;
        (
            WritePolicy {
                schema: "ciel.workspace.write-policy.v1".into(),
                readonly_binding: "a".repeat(64),
                scope: scope.key(),
                issued_at: 1000,
                expires_at: 2000,
                registry,
            },
            scope,
            readonly,
        )
    }
    #[test]
    fn data_validation_cannot_substitute_stale_host_identity_or_expand_the_read_snapshot() {
        let (mut policy, scope, readonly) = fixture();
        assert_eq!(
            policy.validate(&"a".repeat(64), &scope, &readonly, 1100),
            Ok(())
        );
        assert_eq!(
            policy.validate(&"b".repeat(64), &scope, &readonly, 1100),
            Err("write_admission_invalid")
        );
        assert_eq!(
            policy.validate(&"a".repeat(64), &scope, &readonly, 2000),
            Err("write_admission_invalid")
        );
        let rotated = ReadCheckScope::new(
            "owner".into(),
            "agent".into(),
            "deployment-1".into(),
            "new@example.invalid".into(),
        )
        .unwrap();
        assert_eq!(
            policy.validate(&"a".repeat(64), &rotated, &readonly, 1100),
            Err("write_admission_scope")
        );
        policy.registry.documents[0].id = "different-target".into();
        assert_eq!(
            policy.validate(&"a".repeat(64), &scope, &readonly, 1100),
            Err("write_admission_read_scope")
        );
    }
    #[test]
    fn expiration_boundaries_and_mutation_grants_never_change_the_readonly_validator() {
        let (mut policy, scope, readonly) = fixture();
        assert!(policy.registry.validate_read_only().is_err());
        assert!(readonly.validate_read_only().is_ok());
        for (issued, expires, now) in [
            (0, 2000, 1100),
            (1200, 2000, 1100),
            (1000, 1100, 1100),
            (1000, 1000 + 30 * 86400 + 1, 1100),
        ] {
            policy.issued_at = issued;
            policy.expires_at = expires;
            assert_eq!(
                policy.validate(&"a".repeat(64), &scope, &readonly, now),
                Err("write_admission_invalid")
            );
        }
    }
}
