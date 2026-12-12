//! Disposable stdio fixture for the actual SDK/TypeScript conversation integration.
use secretary_core::{
    application::{bus::CommandBus, commands::Command, permissions::PermissionAuthority},
    domain::permission::{PermissionBinding, PermissionCommand, ResourceDefinition},
    journal::Journal,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Command { command: Box<PermissionCommand> },
    Restart,
    Quit,
}
fn emit(value: Value) {
    println!("CIEL_PERMISSION_FIXTURE {value}");
    std::io::stdout().flush().unwrap();
}
async fn compose(path: &std::path::Path, binding: &PermissionBinding) -> CommandBus {
    let journal = Journal::open_permission_bound(path, binding).await.unwrap();
    let authority =
        PermissionAuthority::new(journal.permission_ledger(binding.clone()).unwrap(), "UTC")
            .unwrap();
    CommandBus::new_permissions(authority)
}

#[tokio::test]
#[ignore = "disposable stdio fixture, explicitly run by native conversation Node tests"]
async fn permission_conversation_fixture() {
    assert_eq!(
        std::env::var("CIEL_PERMISSION_CONVERSATION_FIXTURE").as_deref(),
        Ok("synthetic-only")
    );
    let directory = tempfile::tempdir().unwrap();
    let binding = PermissionBinding {
        owner: "owner".into(),
        agent: "agent".into(),
        deployment: "deployment".into(),
    };
    let mut bus = Some(compose(directory.path(), &binding).await);
    let resource = bus
        .as_ref()
        .unwrap()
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
    emit(json!({"kind":"ready","binding":binding,"resource":resource}));
    let mut input = std::io::stdin().lock();
    for _ in 0..2000 {
        let mut line = Vec::new();
        let size = Read::by_ref(&mut input)
            .take(32 * 1024 + 1)
            .read_until(b'\n', &mut line)
            .unwrap();
        if size == 0 {
            break;
        }
        assert!(size <= 32 * 1024 && line.last() == Some(&b'\n'));
        let frame: Frame = serde_json::from_slice(&line).unwrap();
        match frame {
            Frame::Quit => break,
            Frame::Restart => {
                drop(bus.take());
                bus = Some(compose(directory.path(), &binding).await);
                emit(json!({"ok":true,"data":{"restarted":true}}));
            }
            Frame::Command { command } => {
                let result = bus
                    .as_ref()
                    .unwrap()
                    .execute(Command::Permission(*command))
                    .await;
                emit(match result {
                    Ok(data) => json!({"ok":true,"data":data}),
                    Err(error) => json!({"ok":false,"error":{"code":error.1}}),
                });
            }
        }
    }
}
