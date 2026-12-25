use std::os::unix::fs::{PermissionsExt, symlink};

use omuvo_agent_core::NativeItem;

use super::*;

struct Fixture {
    root: PathBuf,
    workspace: PathBuf,
    controls: Arc<Controls>,
}

impl Fixture {
    fn new() -> Self {
        let root = env::temp_dir().join(format!("omuvo-claude-test-{}", Uuid::new_v4()));
        let workspace = root.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let config = root.join("controls.json");
        fs::write(&config, r#"{"read":true}"#).unwrap();
        let controls = Arc::new(Controls::load(&config, &workspace).unwrap());
        Self {
            root,
            workspace,
            controls,
        }
    }

    fn input(&self, name: &str) -> Value {
        json!({"file_path": self.workspace.join(name)})
    }

    fn target(&self, name: &str) -> Option<Target> {
        self.controls.target(&self.workspace, &self.input(name))
    }

    fn request(&self, name: &str) -> Value {
        json!({
            "type": "control_request",
            "request_id": "request_fixture",
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "Read",
                "tool_use_id": "toolu_fixture",
                "decision_reason_type": "rule",
                "decision_reason_rule_source": "flagSettings",
                "server_policy_ask_only": false,
                "input": self.input(name),
            },
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn secure_target_and_snapshot() {
    let fixture = Fixture::new();
    let file = fixture.workspace.join("safe.txt");
    fs::write(&file, "initial fixture").unwrap();
    let pinned = fixture.target("safe.txt").unwrap();
    let snapshot = fixture.controls.snapshot(&pinned).unwrap();
    let copy = snapshot.path();
    assert!(!copy.starts_with(&fixture.workspace));
    assert_eq!(
        fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(copy.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    fs::rename(&file, fixture.workspace.join("old.txt")).unwrap();
    fs::write(&file, "replacement fixture").unwrap();
    assert!(fixture.controls.snapshot(&pinned).is_none());
    assert_eq!(fs::read_to_string(&copy).unwrap(), "initial fixture");
    drop(snapshot);
    assert!(!copy.exists());
    assert!(!copy.parent().unwrap().exists());
}

#[test]
fn rejects_unsafe_paths_and_contents() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    let outside = fixture.root.join("outside.txt");
    fs::write(&outside, "synthetic data").unwrap();
    fs::hard_link(&outside, workspace.join("linked.txt")).unwrap();
    symlink(&outside, workspace.join("symbolic.txt")).unwrap();
    symlink(&fixture.root, workspace.join("directory-link")).unwrap();
    fs::create_dir(workspace.join("directory")).unwrap();
    fs::write(workspace.join(".env"), "fixture").unwrap();
    fs::write(workspace.join("binary.txt"), b"\0fixture").unwrap();
    let oversized = fs::File::create(workspace.join("large.txt")).unwrap();
    oversized.set_len(MAX_FILE + 1).unwrap();
    for filename in [
        "../outside.txt",
        "linked.txt",
        "symbolic.txt",
        "directory-link/outside.txt",
        "directory",
        ".env",
        "large.txt",
    ] {
        assert!(fixture.target(filename).is_none(), "{filename}");
    }
    assert!(
        fixture
            .controls
            .snapshot(&fixture.target("binary.txt").unwrap())
            .is_none()
    );
    assert!(
        fixture
            .controls
            .target(workspace, &json!({"file_path": "relative.txt"}))
            .is_none()
    );
    assert!(
        fixture
            .controls
            .target(
                workspace,
                &json!({"file_path": workspace.join("binary.txt"), "offset": 1})
            )
            .is_none()
    );
    let invalid = fixture.root.join("invalid.json");
    fs::write(&invalid, r#"{"read":true,"mcp":true}"#).unwrap();
    assert!(Controls::load(&invalid, workspace).is_err());
}

async fn approval(
    controls: &mut TurnControls,
    request: &Value,
    turn: &TurnIdentity,
    send: &mpsc::Sender<Event>,
    receive: &mut mpsc::Receiver<Event>,
) -> InteractionHandle {
    assert!(
        controls
            .apply(request, "fixture-session", turn, send)
            .await
            .unwrap()
            .is_none()
    );
    let item = receive.try_recv().unwrap();
    let interaction = receive.try_recv().unwrap();
    let Event::InteractionRequested {
        handle, projection, ..
    } = interaction
    else {
        panic!("expected approval")
    };
    assert_read_item(item, turn, TextStatus::Streaming);
    assert!(
        matches!(projection, Interaction::Approval { reason: Some(ref reason), .. } if reason == "document.txt")
    );
    handle
}

fn assert_read_item(event: Event, turn: &TurnIdentity, status: TextStatus) {
    let Event::Item { item, .. } = event else {
        panic!("expected Read tool item");
    };
    let turn_id = turn.public_hint.as_ref().unwrap();
    assert_eq!(item.key.domain, "claude-history-tool");
    assert_eq!(
        item.key.value,
        format!("{}:toolu_fixture", turn_id.as_str())
    );
    assert_eq!(
        item.projection,
        TimelineItem::Tool {
            item_id: turn_id.clone(),
            turn_id: turn_id.clone(),
            title: "Read".into(),
            tool_kind: "read".into(),
            status,
            truncated: false,
            text: None,
            exit_code: None,
        }
    );
}

#[tokio::test]
async fn approvals_settle_with_current_native_evidence() {
    let fixture = Fixture::new();
    fs::write(fixture.workspace.join("document.txt"), "fixture body").unwrap();
    let turn = crate::turn_identity(Uuid::new_v4());
    let mut first = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let mut second = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let (send, mut receive) = mpsc::channel(16);
    let request = fixture.request("document.txt");
    let stale = approval(&mut first, &request, &turn, &send, &mut receive).await;
    first
        .settle("fixture-session", &turn, &send, None)
        .await
        .unwrap();
    assert!(matches!(receive.try_recv().unwrap(), Event::Item { .. }));
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::InteractionResolved {
            resolution: InteractionResolution::Withdrawn,
            ..
        }
    ));
    assert_eq!(
        fixture
            .controls
            .respond(&stale, InteractionResponse::Approve),
        Err(Error::Missing)
    );
    let active = approval(&mut second, &request, &turn, &send, &mut receive).await;
    assert_ne!(stale, active);
    fixture
        .controls
        .respond(&active, InteractionResponse::Approve)
        .unwrap();
    let answer = second.next_answer().await;
    let response = second.decide(answer).unwrap();
    assert_eq!(response["response"]["response"]["behavior"], "allow");
    let snapshot = PathBuf::from(
        response["response"]["response"]["updatedInput"]["file_path"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(fs::read_to_string(&snapshot).unwrap(), "fixture body");
    let mut evidence = json!({
        "type": "user",
        "session_id": "other-session",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_fixture", "content": "fixture body" }] },
    });
    second
        .apply(&evidence, "fixture-session", &turn, &send)
        .await
        .unwrap();
    assert!(receive.try_recv().is_err());
    assert!(!second.take_follow_up());
    evidence["session_id"] = json!("fixture-session");
    second
        .apply(&evidence, "fixture-session", &turn, &send)
        .await
        .unwrap();
    assert!(second.take_follow_up());
    assert!(!second.take_follow_up());
    assert_read_item(receive.try_recv().unwrap(), &turn, TextStatus::Completed);
    assert!(
        matches!(receive.try_recv().unwrap(), Event::InteractionResolved {
            handle, resolution: InteractionResolution::Responded, ..
        } if handle == active)
    );
    drop(second);
    assert!(!snapshot.exists());
}

#[tokio::test]
async fn user_denial_preserves_redacted_tool_identity() {
    let fixture = Fixture::new();
    fs::write(fixture.workspace.join("document.txt"), "fixture body").unwrap();
    let mut controls = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let turn = crate::turn_identity(Uuid::new_v4());
    let (send, mut receive) = mpsc::channel(16);
    let request = fixture.request("document.txt");
    let handle = approval(&mut controls, &request, &turn, &send, &mut receive).await;
    fixture
        .controls
        .respond(&handle, InteractionResponse::Deny)
        .unwrap();
    let answer = controls.next_answer().await;
    let response = controls.decide(answer).unwrap();
    assert_eq!(response["response"]["response"]["behavior"], "deny");
    assert!(receive.try_recv().is_err());
    let evidence = json!({
        "type": "user",
        "session_id": "fixture-session",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_fixture", "is_error": true, "content": "private path" }] },
    });
    controls
        .apply(&evidence, "fixture-session", &turn, &send)
        .await
        .unwrap();
    assert_read_item(receive.try_recv().unwrap(), &turn, TextStatus::Failed);
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::InteractionResolved {
            handle: resolved,
            resolution: InteractionResolution::Responded,
            ..
        } if resolved == handle
    ));
}

#[tokio::test]
async fn approved_read_error_confirms_decision_but_fails_tool() {
    let fixture = Fixture::new();
    fs::write(fixture.workspace.join("document.txt"), "fixture body").unwrap();
    let mut controls = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let turn = crate::turn_identity(Uuid::new_v4());
    let (send, mut receive) = mpsc::channel(16);
    let request = fixture.request("document.txt");
    let handle = approval(&mut controls, &request, &turn, &send, &mut receive).await;
    fixture
        .controls
        .respond(&handle, InteractionResponse::Approve)
        .unwrap();
    let answer = controls.next_answer().await;
    let response = controls.decide(answer).unwrap();
    assert_eq!(response["response"]["response"]["behavior"], "allow");

    let evidence = json!({
        "type": "user",
        "session_id": "fixture-session",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_fixture", "is_error": true }] },
    });
    controls
        .apply(&evidence, "fixture-session", &turn, &send)
        .await
        .unwrap();
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::Item {
            item: NativeItem {
                projection: TimelineItem::Tool {
                    status: TextStatus::Failed,
                    ..
                },
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::InteractionResolved {
            handle: resolved,
            resolution: InteractionResolution::Responded,
            ..
        } if resolved == handle
    ));
}

#[tokio::test]
async fn approved_read_without_native_evidence_settles_unknown() {
    let fixture = Fixture::new();
    fs::write(fixture.workspace.join("document.txt"), "fixture body").unwrap();
    let mut controls = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let turn = crate::turn_identity(Uuid::new_v4());
    let (send, mut receive) = mpsc::channel(16);
    let request = fixture.request("document.txt");
    let handle = approval(&mut controls, &request, &turn, &send, &mut receive).await;
    fixture
        .controls
        .respond(&handle, InteractionResponse::Approve)
        .unwrap();
    let answer = controls.next_answer().await;
    let response = controls.decide(answer).unwrap();
    assert_eq!(response["response"]["response"]["behavior"], "allow");
    controls
        .settle("fixture-session", &turn, &send, None)
        .await
        .unwrap();
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::Item {
            item: NativeItem {
                projection: TimelineItem::Tool {
                    status: TextStatus::Unknown,
                    ..
                },
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        receive.try_recv().unwrap(),
        Event::InteractionResolved {
            handle: resolved,
            resolution: InteractionResolution::Unknown,
            ..
        } if resolved == handle
    ));
}

#[tokio::test]
async fn untrusted_permission_sources_get_denial_without_approval() {
    let fixture = Fixture::new();
    fs::write(fixture.workspace.join("document.txt"), "fixture data").unwrap();
    let turn = crate::turn_identity(Uuid::new_v4());
    let mut controls = TurnControls::new(fixture.controls.clone(), &fixture.workspace);
    let (events, mut receive) = mpsc::channel(16);
    let mut request = fixture.request("document.txt");
    request["request"]["decision_reason_rule_source"] = json!("policySettings");
    let response = controls
        .apply(&request, "fixture-session", &turn, &events)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response["response"]["response"]["behavior"], "deny");
    assert!(receive.try_recv().is_err());
    assert!(!controls.has_pending());
    let evidence = json!({
        "type": "user",
        "session_id": "fixture-session",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_fixture", "is_error": true }] },
    });
    controls
        .apply(&evidence, "fixture-session", &turn, &events)
        .await
        .unwrap();
    assert_read_item(receive.try_recv().unwrap(), &turn, TextStatus::Failed);
    assert!(controls.take_follow_up());
    controls
        .apply(&evidence, "fixture-session", &turn, &events)
        .await
        .unwrap();
    assert!(!controls.take_follow_up());
    assert!(receive.try_recv().is_err());
}

#[test]
fn valid_endpoint_accepts_http_and_https_only() {
    for valid in [
        "http://127.0.0.1:8080",
        "https://api.example.com/v1",
        "http://localhost:11434/api",
    ] {
        assert!(
            valid_endpoint(std::ffi::OsStr::new(valid)),
            "expected valid: {valid}"
        );
    }
    for invalid in [
        "",
        "file:///etc/passwd",
        "ftp://example.com",
        "http://",
        "https://",
        "http://host /path",
        " https://api.example.com",
        "https://api.example.com\n",
        "javascript:alert(1)",
    ] {
        assert!(
            !valid_endpoint(std::ffi::OsStr::new(invalid)),
            "expected invalid: {invalid}"
        );
    }
}

#[test]
fn safe_path_allows_unicode_brackets_and_at_while_blocking_secrets() {
    let fixture = Fixture::new();
    let workspace = &fixture.workspace;
    for relative in ["apps/[id]/page.tsx", "@types/demo.d.ts", "文档/说明.md"] {
        let full = workspace.join(relative);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, "ok").unwrap();
        assert!(
            fixture.target(relative).is_some(),
            "expected safe: {relative}"
        );
    }
    for blocked in [".env", "secret.txt", "id_rsa", "cert.pem", "../outside.txt"] {
        assert!(
            !safe_path(Path::new(blocked)),
            "expected blocked: {blocked}"
        );
    }
    assert!(!safe_path(Path::new("bad\nname.txt")));
    assert!(!safe_path(Path::new("bad:name.txt")));
}
