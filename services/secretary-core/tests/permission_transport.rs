//! HTTP role and mutual-proof behavior through the real bus/SQLite journal.
use ring::hmac;
use secretary_core::{
    application::{commands::Command, permissions::PermissionAuthority},
    domain::permission::{PermissionBinding, PermissionCommand},
    infrastructure::{journal::Journal, permission_protocol::PermissionProtocol},
    presentation::permission_http,
    CommandBus,
};
use serde_json::{json, Value};

fn key(role: &str) -> String {
    if role == "native" {
        "1".repeat(64)
    } else {
        "2".repeat(64)
    }
}
fn mac(key: &str, parts: &[&[u8]]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let mut context = hmac::Context::with_key(&key);
    for part in parts {
        context.update(part);
    }
    context
        .sign()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn binding() -> PermissionBinding {
    PermissionBinding {
        owner: "owner".into(),
        agent: "agent".into(),
        deployment: "deployment".into(),
    }
}
struct Fixture {
    client: reqwest::Client,
    bus: CommandBus,
    url: String,
    generation: String,
    server: tokio::task::JoinHandle<()>,
    _directory: tempfile::TempDir,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let journal = Journal::open_permission_bound(directory.path(), &binding())
            .await
            .unwrap();
        let authority =
            PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC").unwrap();
        let bus = CommandBus::new_permissions(authority);
        let generation = uuid::Uuid::new_v4().to_string();
        let protocol = PermissionProtocol::new(
            &key("native"),
            &key("operator"),
            generation.clone(),
            binding(),
        )
        .unwrap();
        let router = permission_http::router(bus.clone(), protocol).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap(),
            bus,
            url,
            generation,
            server,
            _directory: directory,
        }
    }
    fn frame(&self, command: Value) -> Value {
        json!({"generation":self.generation,"nonce":uuid::Uuid::new_v4().to_string(),"binding":binding(),"command":command})
    }
    async fn send(&self, role: &str, signing_key: &str, frame: &Value) -> (u16, Value) {
        let bytes = serde_json::to_vec(frame).unwrap();
        let proof = mac(
            signing_key,
            &[
                b"ciel.permission.request.v1\0",
                role.as_bytes(),
                b"\0",
                &bytes,
            ],
        );
        let response = self
            .client
            .post(format!("{}/v1/permissions/{role}", self.url))
            .header("x-ciel-permission-proof", proof)
            .body(bytes)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let signed = response
            .headers()
            .get("x-ciel-permission-proof")
            .map(|value| value.to_str().unwrap().to_string());
        assert_eq!(response.headers().get("cache-control").unwrap(), "no-store");
        let bytes = response.bytes().await.unwrap();
        if status != 401 {
            let expected = mac(
                &key(role),
                &[
                    b"ciel.permission.response.v1\0",
                    role.as_bytes(),
                    b"\0",
                    self.generation.as_bytes(),
                    b"\0",
                    frame["nonce"].as_str().unwrap().as_bytes(),
                    b"\0",
                    status.to_string().as_bytes(),
                    b"\0",
                    &bytes,
                ],
            );
            assert_eq!(signed.as_deref(), Some(expected.as_str()));
        } else {
            assert!(signed.is_none());
        }
        (status, serde_json::from_slice(&bytes).unwrap())
    }
    async fn command(&self, role: &str, command: Value) -> (u16, Value) {
        self.send(role, &key(role), &self.frame(command)).await
    }
}
fn resource() -> Value {
    json!({"action":"register","resource":{"physical_id":"fixture-sheet","principal":"fixture-service","alias":"money","display_name":"Money"}})
}

#[tokio::test]
async fn roles_authenticate_exact_requests_and_complete_one_durable_owner_consent() {
    let fixture = Fixture::new().await;
    for role in ["native", "operator"] {
        let hello: Value = fixture
            .client
            .get(format!("{}/v1/permissions/{role}/challenge", fixture.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let expected = mac(
            &key(role),
            &[
                b"ciel.permission.server.v1\0",
                role.as_bytes(),
                b"\0",
                fixture.generation.as_bytes(),
                b"\0owner\0agent\0deployment",
            ],
        );
        assert_eq!(
            hello,
            json!({"generation":fixture.generation,"proof":expected})
        );
    }
    let (status, created) = fixture.command("operator", resource()).await;
    assert_eq!(status, 200);
    let id = created["data"]["resource_id"].clone();
    let route = json!({"host":"host","channel":"test","account":"account","conversation":"private","private":true});
    let (status,proposed)=fixture.command("native",json!({"action":"propose","request_id":"proposal","resource_id":id,"route":route,"scope":{"tabs":{"kind":"all"},"actions":["read","literal_write"]},"renew":false,"replace_pending":false})).await;
    assert_eq!(status, 200);
    let proposed = &proposed["data"];
    let (status, claim) = fixture
        .command(
            "native",
            json!({"action":"prepare_delivery","proposal_id":"proposal"}),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(claim["data"]["claimed"], true);
    let delivery = json!({"action":"delivery","delivery_id":"observed","proposal_id":"proposal","route":route,"scope_digest":proposed["scope_digest"],"proposal_digest":proposed["proposal_digest"],"state":"sent","message_id":"summary"});
    assert_eq!(fixture.command("native", delivery).await.0, 200);
    let reply = json!({"action":"decide","route":route,"sender":"owner","message_id":"reply","reply_to":"summary","text":"allow"});
    let (status, receipt) = fixture.command("native", reply.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(receipt["data"]["outcome"], "accepted");
    assert_eq!(fixture.command("native", reply).await.1, receipt);
    let (status, current) = fixture
        .command("native", json!({"action":"inspect","resource_id":id}))
        .await;
    assert_eq!(status, 200);
    assert_eq!(current["data"]["status"], "active");
    assert_eq!(current["data"]["execution_ready"], false);
    assert_eq!(
        fixture
            .command("operator", json!({"action":"revoke","resource_id":id}))
            .await
            .0,
        200
    );
    assert_eq!(
        fixture
            .command("native", json!({"action":"inspect","resource_id":id}))
            .await
            .1["data"]["status"],
        "revoked"
    );
}

#[tokio::test]
async fn wrong_roles_proofs_bindings_generations_and_replays_never_dispatch() {
    let fixture = Fixture::new().await;
    assert_eq!(fixture.command("native", resource()).await.0, 403);
    for command in [
        json!({"action":"prepare_delivery","proposal_id":"missing"}),
        json!({"action":"propose","request_id":"p","resource_id":"r","route":{"host":"host","channel":"test","account":"account","conversation":"private","private":true},"scope":{"tabs":{"kind":"all"},"actions":["read"]},"renew":false,"replace_pending":false}),
    ] {
        let (status, error) = fixture.command("operator", command).await;
        assert_eq!(status, 403);
        assert_eq!(error["error"]["code"], "permission_role_forbidden");
    }
    let frame = fixture.frame(resource());
    assert_eq!(
        fixture.send("operator", &key("native"), &frame).await.0,
        401
    );
    let mut foreign = frame.clone();
    foreign["binding"]["agent"] = json!("other");
    assert_eq!(
        fixture.send("operator", &key("operator"), &foreign).await.0,
        401
    );
    foreign = frame.clone();
    foreign["generation"] = json!(uuid::Uuid::new_v4().to_string());
    assert_eq!(
        fixture.send("operator", &key("operator"), &foreign).await.0,
        401
    );
    foreign = frame.clone();
    foreign["role"] = json!("native");
    assert_eq!(
        fixture.send("operator", &key("operator"), &foreign).await.0,
        401
    );
    let (status, _) = fixture.send("operator", &key("operator"), &frame).await;
    assert_eq!(status, 200);
    assert_eq!(
        fixture.send("operator", &key("operator"), &frame).await.0,
        401
    );
    let found = fixture
        .bus
        .execute(Command::Permission(PermissionCommand::Register {
            resource: serde_json::from_value(resource()["resource"].clone()).unwrap(),
        }))
        .await
        .unwrap();
    assert_eq!(found["epoch"], 0);
}

#[tokio::test]
async fn authentication_precedes_decode_and_unknown_routes_never_become_source_access() {
    let fixture = Fixture::new().await;
    let response = fixture
        .client
        .post(format!("{}/v1/permissions/native", fixture.url))
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "permission_authentication_failed");
    for path in [
        "/v1/command",
        "/v1/setup",
        "/v1/write-tasks/native",
        "/v1/permissions/model",
    ] {
        assert_eq!(
            fixture
                .client
                .post(format!("{}{path}", fixture.url))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    let response = fixture
        .client
        .post(format!("{}/v1/permissions/native", fixture.url))
        .body(vec![b'x'; 32769])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    let frame = fixture.frame(json!({"action":"inspect_proposal","proposal_id":"missing"}));
    let (status, error) = fixture.send("native", &key("native"), &frame).await;
    assert_eq!(status, 404);
    assert_eq!(error["error"]["code"], "permission_proposal_not_found");
}

#[test]
fn invalid_keys_and_generation_are_refused_before_composition() {
    for (native, operator, generation) in [
        (
            "1".repeat(64),
            "1".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            "z".repeat(64),
            "2".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            "1".repeat(63),
            "2".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            "1".repeat(65),
            "2".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            "1".repeat(64),
            "2".repeat(65),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            "1".repeat(64),
            "F".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        (
            String::new(),
            "2".repeat(64),
            uuid::Uuid::new_v4().to_string(),
        ),
        ("1".repeat(64), "2".repeat(64), "not-a-generation".into()),
    ] {
        assert_eq!(
            PermissionProtocol::new(&native, &operator, generation, binding())
                .err()
                .unwrap()
                .1,
            "permission_authentication_failed"
        );
    }
}

#[test]
fn ordinary_startup_refuses_permission_flag_before_any_configuration_or_provider_io() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_secretary-core"))
        .env_clear()
        .env("CIEL_PERMISSION_CONTROL_ENABLED", "true")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("permission profile requires the explicit permissions entry"));
    assert!(output.stdout.is_empty());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_secretary-core"))
        .env_clear()
        .args(["service", "permissions", "--adopt-ledger"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("permission_protected_identity_required")
            || error.contains("permission_profile_not_enabled")
    );
    assert!(output.stdout.is_empty());
}

#[tokio::test]
async fn router_refuses_a_foreign_binding_before_mounting_any_routes() {
    let fixture = Fixture::new().await;
    for field in ["owner", "agent", "deployment"] {
        let mut foreign = serde_json::to_value(binding()).unwrap();
        foreign[field] = json!("foreign");
        let protocol = PermissionProtocol::new(
            &key("native"),
            &key("operator"),
            uuid::Uuid::new_v4().to_string(),
            serde_json::from_value(foreign).unwrap(),
        )
        .unwrap();
        assert_eq!(
            permission_http::router(fixture.bus.clone(), protocol)
                .err()
                .unwrap()
                .1,
            "permission_profile_required"
        );
    }
}

#[tokio::test]
async fn oversized_persisted_proposal_returns_a_signed_refusal_without_truncation() {
    let fixture = Fixture::new().await;
    let (_, created) = fixture.command("operator", resource()).await;
    let command = |request_id: &str, zeros: usize, replace_pending: bool| {
        serde_json::from_value::<PermissionCommand>(json!({
            "action":"propose", "request_id":request_id,
            "resource_id":created["data"]["resource_id"], "replace_pending":replace_pending,
            "route":{"host":"host","channel":"test","account":"account","conversation":"private","private":true},
            "scope":{"tabs":{"kind":"selected","tabs":[{
                "sheet_id":0,"range":format!("A{}1:B2", "0".repeat(zeros))
            }]},"actions":["read"]}
        })).unwrap()
    };
    let baseline = fixture
        .bus
        .execute(Command::Permission(command(
            "small-persisted-proposal",
            31000,
            false,
        )))
        .await
        .unwrap();
    let zeros = 31000 + 32760 - serde_json::to_vec(&baseline).unwrap().len();
    let persisted = fixture
        .bus
        .execute(Command::Permission(command(
            "large-persisted-proposal",
            zeros,
            true,
        )))
        .await
        .unwrap();
    assert!(serde_json::to_vec(&persisted).unwrap().len() <= 32768);
    let (status, body) = fixture
        .command(
            "native",
            json!({
                "action":"inspect_proposal", "proposal_id":"large-persisted-proposal"
            }),
        )
        .await;
    assert_eq!(status, 413);
    assert_eq!(
        body,
        json!({"ok":false,"error":{"code":"permission_response_too_large"}})
    );
    let retained = fixture
        .bus
        .execute(Command::Permission(PermissionCommand::InspectProposal {
            proposal_id: "large-persisted-proposal".into(),
        }))
        .await
        .unwrap();
    assert_eq!(retained["proposal"], persisted);
}

#[tokio::test]
async fn every_command_has_an_explicit_native_and_operator_role() {
    let fixture = Fixture::new().await;
    let route = json!({"host":"host","channel":"test","account":"account","conversation":"private","private":true});
    let cases = [
        (resource(), false, true, None),
        (
            json!({"action":"propose","request_id":"p","resource_id":"missing","route":route,"scope":{"tabs":{"kind":"all"},"actions":["read"]}}),
            true,
            false,
            Some("permission_resource_not_found"),
        ),
        (
            json!({"action":"inspect","resource_id":"missing"}),
            true,
            true,
            Some("permission_resource_not_found"),
        ),
        (
            json!({"action":"inspect_proposal","proposal_id":"missing"}),
            true,
            true,
            Some("permission_proposal_not_found"),
        ),
        (
            json!({"action":"prepare_delivery","proposal_id":"missing"}),
            true,
            false,
            Some("permission_proposal_not_found"),
        ),
        (
            json!({"action":"delivery","delivery_id":"d","proposal_id":"missing","route":route,"scope_digest":"0".repeat(64),"proposal_digest":"0".repeat(64),"state":"unknown","message_id":null}),
            true,
            false,
            Some("permission_proposal_not_found"),
        ),
        (
            json!({"action":"decide","route":route,"sender":"owner","message_id":"reply","reply_to":null,"text":"allow"}),
            true,
            false,
            Some("permission_proposal_not_found"),
        ),
        (
            json!({"action":"revoke","resource_id":"missing"}),
            false,
            true,
            Some("permission_resource_not_found"),
        ),
    ];
    for (command, native, operator, error) in cases {
        for (role, allowed) in [("native", native), ("operator", operator)] {
            let (status, body) = fixture.command(role, command.clone()).await;
            if !allowed {
                assert_eq!(status, 403, "{role}: {command}");
                assert_eq!(
                    body,
                    json!({"ok":false,"error":{"code":"permission_role_forbidden"}})
                );
            } else if let Some(code) = error {
                assert_eq!(status, 404, "{role}: {command}");
                assert_eq!(body, json!({"ok":false,"error":{"code":code}}));
            } else {
                assert_eq!(status, 200, "{role}: {command}");
                assert_eq!(body["ok"], true);
                assert_eq!(body["data"]["definition"], command["resource"]);
            }
        }
    }
    let unknown = fixture.frame(json!({"action":"future_command"}));
    assert_eq!(
        fixture.send("native", &key("native"), &unknown).await.0,
        401
    );
}

#[test]
fn core_accepts_parseable_generation_representations() {
    let generation = uuid::Uuid::new_v4();
    for text in [
        generation.simple().to_string(),
        generation.to_string().to_uppercase(),
        generation.urn().to_string(),
    ] {
        assert!(PermissionProtocol::new(&key("native"), &key("operator"), text, binding()).is_ok());
    }
}

#[tokio::test]
async fn consent_transport_cannot_construct_internal_job_commands() {
    let fixture = Fixture::new().await;
    for role in ["native", "operator"] {
        for request in [
            json!({"action":"job","inspect":{"job_id":"job"}}),
            json!({"action":"job","job_id":"job"}),
            json!({"action":"inspect","resource_id":"sheet","job":{"action":"reserve"}}),
        ] {
            let (status, body) = fixture.command(role, request).await;
            assert_eq!(status, 401);
            assert_eq!(body["error"]["code"], "permission_authentication_failed");
        }
    }
}
