//! Disposable HTTP Core fixture; no production startup or host qualification.
use secretary_core::{
    application::{commands::Command, permissions::PermissionAuthority},
    domain::permission::{PermissionBinding, PermissionCommand, ResourceDefinition},
    infrastructure::{journal::Journal, permission_protocol::PermissionProtocol},
    presentation::permission_http,
    CommandBus,
};
use serde_json::json;
use std::io::Write;

#[tokio::test]
#[ignore = "explicitly run by the actual SDK permission HTTP integration"]
async fn permission_controller_fixture() {
    assert_eq!(
        std::env::var("CIEL_PERMISSION_HTTP_FIXTURE").as_deref(),
        Ok("synthetic-only")
    );
    let directory = tempfile::tempdir().unwrap();
    let binding = PermissionBinding {
        owner: std::env::var("CIEL_PERMISSION_HTTP_FIXTURE_OWNER")
            .unwrap_or_else(|_| "owner".into()),
        agent: "agent".into(),
        deployment: "deployment".into(),
    };
    let journal = Journal::open_permission_bound(directory.path(), &binding)
        .await
        .unwrap();
    let authority =
        PermissionAuthority::new(journal.permission_ledger(binding.clone()).unwrap(), "UTC")
            .unwrap();
    let bus = CommandBus::new_permissions(authority);
    let resource = bus
        .execute(Command::Permission(PermissionCommand::Register {
            resource: ResourceDefinition {
                physical_id: "synthetic-sheet".into(),
                principal: "synthetic-service".into(),
                alias: "money".into(),
                display_name: "Personal finance".into(),
            },
        }))
        .await
        .unwrap();
    let protocol = PermissionProtocol::new(
        &"1".repeat(64),
        &"2".repeat(64),
        uuid::Uuid::new_v4().to_string(),
        binding.clone(),
    )
    .unwrap();
    let router = permission_http::router(bus, protocol).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!(
        "CIEL_PERMISSION_HTTP_FIXTURE {}",
        json!({"binding":binding,"resource":resource,"url":format!("http://{}",listener.local_addr().unwrap())})
    );
    std::io::stdout().flush().unwrap();
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            tokio::task::spawn_blocking(|| {
                let mut input = String::new();
                std::io::stdin().read_line(&mut input).unwrap();
                assert!(input.is_empty() || input == "stop\n");
            })
            .await
            .unwrap();
        })
        .await
        .unwrap();
}
