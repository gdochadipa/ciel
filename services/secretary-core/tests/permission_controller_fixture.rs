//! Disposable HTTP Core fixture; no production startup or host qualification.
use secretary_core::{
    application::{commands::Command, permissions::PermissionAuthority},
    domain::permission::{PermissionBinding, PermissionCommand, ResourceDefinition},
    infrastructure::{journal::Journal, permission_protocol::PermissionProtocol},
    presentation::permission_http,
    CommandBus,
};
use serde_json::json;
use std::{
    io::{BufRead, Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
};

fn fixture_directory() -> (PathBuf, Option<tempfile::TempDir>) {
    if let Ok(path) = std::env::var("CIEL_PERMISSION_HTTP_FIXTURE_STATE") {
        let path = PathBuf::from(path);
        assert!(path.is_absolute());
        assert_eq!(std::fs::canonicalize(&path).unwrap(), path);
        let metadata = std::fs::symlink_metadata(&path).unwrap();
        assert!(metadata.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(metadata.uid(), unsafe { libc::geteuid() });
            assert_eq!(metadata.mode() & 0o777, 0o700);
        }
        let marker = path.join(".ciel-permission-fixture");
        assert!(std::fs::symlink_metadata(&marker).unwrap().is_file());
        assert_eq!(std::fs::read(marker).unwrap(), b"synthetic-only\n");
        (path, None)
    } else {
        let directory = tempfile::tempdir().unwrap();
        (directory.path().into(), Some(directory))
    }
}

fn controls(clock: &AtomicI64) {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    loop {
        let mut line = String::new();
        let bytes = (&mut input).take(1025).read_line(&mut line).unwrap();
        assert!(bytes <= 1024);
        if bytes == 0 || line == "stop\n" {
            return;
        }
        let command: serde_json::Value = serde_json::from_str(&line).unwrap();
        let object = command.as_object().unwrap();
        assert_eq!(object.len(), 2);
        let id = object.get("id").unwrap().as_u64().unwrap();
        let now = object.get("set_time").unwrap().as_i64().unwrap();
        assert!((1..=8_640_000_000_000_i64).contains(&now));
        assert!(now >= clock.load(Ordering::SeqCst));
        clock.store(now, Ordering::SeqCst);
        println!(
            "CIEL_PERMISSION_HTTP_FIXTURE_CONTROL {}",
            json!({"id":id,"now":now})
        );
        std::io::stdout().flush().unwrap();
    }
}

#[tokio::test]
#[ignore = "explicitly run by the actual SDK permission HTTP integration"]
async fn permission_controller_fixture() {
    assert_eq!(
        std::env::var("CIEL_PERMISSION_HTTP_FIXTURE").as_deref(),
        Ok("synthetic-only")
    );
    let (directory, _temporary_directory) = fixture_directory();
    let now = std::env::var("CIEL_PERMISSION_HTTP_FIXTURE_NOW")
        .map(|value| value.parse::<i64>().unwrap())
        .unwrap_or_else(|_| chrono::Utc::now().timestamp());
    assert!((1..=8_640_000_000_000_i64).contains(&now));
    let clock = Arc::new(AtomicI64::new(now));
    let binding = PermissionBinding {
        owner: std::env::var("CIEL_PERMISSION_HTTP_FIXTURE_OWNER")
            .unwrap_or_else(|_| "owner".into()),
        agent: "agent".into(),
        deployment: "deployment".into(),
    };
    let journal = Journal::open_permission_bound(&directory, &binding)
        .await
        .unwrap();
    let source = Arc::clone(&clock);
    let authority =
        PermissionAuthority::new(journal.permission_ledger(binding.clone()).unwrap(), "UTC")
            .unwrap()
            .with_clock(move || source.load(Ordering::SeqCst));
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
    let port = std::env::var("CIEL_PERMISSION_HTTP_FIXTURE_PORT")
        .map(|value| value.parse::<u16>().unwrap())
        .unwrap_or(0);
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    println!(
        "CIEL_PERMISSION_HTTP_FIXTURE {}",
        json!({"binding":binding,"resource":resource,"now":now,"url":format!("http://{}",listener.local_addr().unwrap())})
    );
    std::io::stdout().flush().unwrap();
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            tokio::task::spawn_blocking(move || controls(&clock))
                .await
                .unwrap();
        })
        .await
        .unwrap();
}
