use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use serde_json::{json, to_string};

use super::*;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("omuvo-profile-status-{}", new_id().as_str()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::create_dir(path.join("workspace")).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path.join("state"))
            .unwrap();
        let script = path.join("codex.mjs");
        let contents = include_str!("../tests/fixtures/core-native.mjs")
            .replace(
                "__OMUVO_WORKSPACE__",
                &to_string(&path.join("workspace").canonicalize().unwrap()).unwrap(),
            )
            .replace(
                "__OMUVO_TEST_JOURNAL__",
                &to_string(&path.join("journal")).unwrap(),
            )
            .replace("__OMUVO_HISTORY__", "[]");
        fs::write(&script, contents).unwrap();
        fs::set_permissions(script, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    async fn open(&self, codex: bool) -> std::result::Result<Runtime, StartupError> {
        Runtime::open_configured_agents(
            AgentExecutables {
                codex: codex.then_some(self.0.join("codex.mjs")).as_deref(),
                pi: Some(&self.0.join("missing-pi")),
                ..AgentExecutables::default()
            },
            &self.0.join("workspace"),
            &self.0.join("state"),
        )
        .await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn handshake(
    peer: &mut Connection,
    messages: &mut mpsc::Receiver<Message>,
    request: Request,
) -> HelloResult {
    assert!(peer.request(request).await);
    let Message::Response(Response::Success(response)) = messages.try_recv().unwrap() else {
        panic!("expected successful hello response");
    };
    let ResponseResult::Hello(hello) = response.result else {
        panic!("expected hello result");
    };
    hello
}

#[tokio::test]
async fn negotiated_status_keeps_failed_profiles_and_respects_the_peer_grants() {
    let fixture = Fixture::new();
    let runtime = fixture.open(true).await.unwrap();
    for (access, enhanced) in [
        (Access::Observe, true),
        (Access::Control, true),
        (Access::Control, false),
    ] {
        let mut capabilities = vec![
            AGENT_PROFILES_CAPABILITY,
            "Session.list",
            "Session.create",
            "Operation.get",
        ];
        if enhanced {
            capabilities.push(AGENT_PROFILE_STATUS_CAPABILITY);
        }
        let (mut peer, mut messages) = runtime.connect("fixture", access).unwrap();
        let request = serde_json::from_value(json!({
            "kind": "request", "method": "Protocol.hello", "requestId": "hello",
            "params": {"supportedVersions": ["1"], "requestedCapabilities": capabilities},
        }))
        .unwrap();
        let hello = handshake(&mut peer, &mut messages, request).await;
        let profiles = hello.profiles.unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile_id.as_str(), "codex");
        assert_eq!(hello.profile_status.is_some(), enhanced);

        let request = serde_json::from_value(json!({
            "kind": "request", "method": "Session.list", "requestId": "list", "params": {},
        }))
        .unwrap();
        let Some(ResponseResult::SessionList(list)) =
            runtime.route(&peer.id, request).await.unwrap()
        else {
            panic!("expected session list");
        };
        assert_eq!(list.sessions.len(), 1);
        assert_eq!(list.profile_status.is_some(), enhanced);
        if let Some(status) = list.profile_status {
            assert_eq!(status.len(), 2);
            assert!(status[0].available);
            assert_eq!(
                status[0].capabilities.contains(&Capability::SessionCreate),
                access == Access::Control,
            );
            assert!(!status[0].history_unavailable);
            assert_eq!(status[1].profile_id.as_str(), "pi");
            assert!(!status[1].available);
            assert!(status[1].capabilities.is_empty());
            assert!(status[1].history_unavailable);
        }
    }
}

#[tokio::test]
async fn missing_profiles_do_not_change_startup_when_none_are_available() {
    let fixture = Fixture::new();
    assert!(matches!(
        fixture.open(false).await,
        Err(StartupError::Adapter)
    ));
}

#[tokio::test]
async fn successful_path_discovery_does_not_report_missing_automatic_candidates() {
    let fixture = Fixture::new();
    let runtime = Runtime::probe_agents(
        AgentExecutables {
            codex: Some(&fixture.0.join("codex.mjs")),
            claude: Some(&fixture.0.join("missing-claude")),
            pi: Some(&fixture.0.join("missing-pi")),
        },
        &fixture.0.join("workspace"),
        &fixture.0.join("state"),
        false,
    )
    .await
    .unwrap();
    let (mut peer, mut messages) = runtime.connect("fixture", Access::Observe).unwrap();
    let request = serde_json::from_value(json!({
        "kind": "request", "method": "Protocol.hello", "requestId": "hello",
        "params": {"supportedVersions": ["1"], "requestedCapabilities": [AGENT_PROFILE_STATUS_CAPABILITY, "Session.list"]},
    }))
    .unwrap();
    let hello = handshake(&mut peer, &mut messages, request).await;
    let status = hello.profile_status.unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].profile_id.as_str(), "codex");
    assert!(status[0].available);

    let request = serde_json::from_value(json!({
        "kind": "request", "method": "Session.list", "requestId": "list", "params": {},
    }))
    .unwrap();
    let Some(ResponseResult::SessionList(list)) = runtime.route(&peer.id, request).await.unwrap()
    else {
        panic!("expected session list");
    };
    assert_eq!(list.sessions.len(), 1);
    assert_eq!(list.profile_status.unwrap(), status);
}

#[tokio::test]
async fn total_history_failure_is_visible_only_to_clients_that_negotiated_status() {
    let fixture = Fixture::new();
    let script = fixture.0.join("codex.mjs");
    let source = fs::read_to_string(&script).unwrap().replace(
        "reply({ data: [thread], nextCursor: null });",
        r#"emit({ id: request.id, error: { code: -32603, message: "fixture history failure" } });"#,
    );
    fs::write(script, source).unwrap();
    let runtime = fixture.open(true).await.unwrap();
    for enhanced in [true, false] {
        let mut capabilities = vec!["Session.list"];
        if enhanced {
            capabilities.push(AGENT_PROFILE_STATUS_CAPABILITY);
        }
        let (mut peer, mut messages) = runtime.connect("fixture", Access::Observe).unwrap();
        let request = serde_json::from_value(json!({
            "kind": "request", "method": "Protocol.hello", "requestId": "hello",
            "params": {"supportedVersions": ["1"], "requestedCapabilities": capabilities},
        }))
        .unwrap();
        handshake(&mut peer, &mut messages, request).await;
        let request = serde_json::from_value(json!({
            "kind": "request", "method": "Session.list", "requestId": "list", "params": {},
        }))
        .unwrap();
        let result = runtime.route(&peer.id, request).await;
        if enhanced {
            let Some(ResponseResult::SessionList(list)) = result.unwrap() else {
                panic!("expected unavailable sources with the session list");
            };
            assert!(list.sessions.is_empty());
            assert!(
                list.profile_status
                    .unwrap()
                    .iter()
                    .all(|profile| profile.history_unavailable)
            );
        } else {
            assert!(result.is_err());
        }
    }
}
