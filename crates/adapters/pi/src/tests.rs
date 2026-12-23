use std::{env, fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use omuvo_agent_core::StartOutcome;
use omuvo_protocol::{Id, TextStatus, TimelineItem, TurnStatus};
use serde_json::json;
use tokio::{sync::mpsc, time::timeout};

use super::{Error, Event, PiAdapter, Uuid, history::Directory};

struct Fixture {
    root: PathBuf,
    cwd: PathBuf,
    sessions: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = env::temp_dir().join(format!("omuvo-pi-history-{}", Uuid::new_v4()));
        let cwd = root.join("work");
        let sessions = root.join("pi-sessions");
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(&sessions).unwrap();
        Self {
            root,
            cwd,
            sessions,
        }
    }

    fn directory(&self) -> Directory {
        Directory::new(&self.root, Some(self.sessions.clone()), &self.cwd).unwrap()
    }

    async fn open(&self) -> (PiAdapter, mpsc::Receiver<Event>) {
        let executable = self.root.join("pi");
        fs::write(&executable, include_str!("../fixtures/pi.mjs")).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        PiAdapter::open_with_config(
            &executable,
            &self.cwd,
            self.root.clone(),
            Some(self.sessions.clone()),
        )
        .await
        .unwrap()
    }

    fn commands(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("rpc-journal"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn processes(&self) -> Vec<u32> {
        fs::read_to_string(self.root.join("rpc-processes"))
            .unwrap()
            .lines()
            .map(|line| line.parse().unwrap())
            .collect()
    }

    fn write(&self, id: Uuid, cwd: &std::path::Path, messages: &[serde_json::Value]) -> PathBuf {
        let path = self
            .sessions
            .join(format!("2026-01-01T00-00-00_{id}.jsonl"));
        let header = json!({"type":"session","version":3,"id":id.to_string(),"cwd":cwd,"timestamp":"2026-01-01T00:00:00.000Z"});
        let lines = std::iter::once(&header)
            .chain(messages)
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        fs::write(&path, lines).unwrap();
        path
    }
}

async fn event(events: &mut mpsc::Receiver<Event>) -> Event {
    timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap()
}

async fn complete_turn(
    adapter: &PiAdapter,
    events: &mut mpsc::Receiver<Event>,
    session: &omuvo_agent_core::NativeSession,
    suffix: &str,
) -> String {
    let text = format!("complete {suffix}");
    adapter
        .start_turn(
            &session.id,
            &Id::new(suffix).unwrap(),
            &text,
            session.directory.as_ref().unwrap(),
        )
        .await
        .unwrap();
    let Event::Started { turn, .. } = event(events).await else {
        panic!("expected a confirmed turn");
    };
    let Event::Item {
        item,
        turn: observed,
        ..
    } = event(events).await
    else {
        panic!("expected the final assistant item");
    };
    assert_eq!(observed, turn);
    assert!(
        matches!(item.projection, TimelineItem::Assistant { text: answer, .. } if answer == text)
    );
    assert!(matches!(
        event(events).await,
        Event::Finished { turn: observed, status: TurnStatus::Completed, .. } if observed == turn
    ));
    turn.native_id
}

#[tokio::test]
async fn reuses_the_session_process_and_ignores_late_frames_then_reopens_native_history() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.cwd).await.unwrap().unwrap();
    let first = complete_turn(&adapter, &mut events, &session, "first").await;
    let process = fixture.processes();
    assert_eq!(process.len(), 1);
    assert!(adapter.is_loaded(&session.id).await.unwrap());
    let second = complete_turn(&adapter, &mut events, &session, "second").await;
    assert_ne!(first, second);
    assert_eq!(fixture.processes(), process);
    assert!(adapter.release(&session.id).await.unwrap());
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    let third = complete_turn(&adapter, &mut events, &session, "third").await;
    let processes = fixture.processes();
    assert_eq!(processes.len(), 2);
    assert_ne!(processes[0], processes[1]);
    let history = adapter.read(&session.id).await.unwrap();
    assert_eq!(history.session.id, session.id);
    let native_ids = history
        .turns
        .iter()
        .map(|turn| turn.identity.native_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(native_ids, [first, second, third]);
    assert!(adapter.release(&session.id).await.unwrap());
}

#[tokio::test]
async fn closes_a_stale_connection_without_sending_the_prompt() {
    assert_rejects_changed_history(false).await;
    assert_rejects_changed_history(true).await;
}

async fn assert_rejects_changed_history(truncate: bool) {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.cwd).await.unwrap().unwrap();
    complete_turn(&adapter, &mut events, &session, "first").await;
    let path = fixture
        .directory()
        .locate(super::parse_id(&session.id).unwrap())
        .unwrap()
        .path;
    if truncate {
        let header = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{}\n", header.lines().next().unwrap())).unwrap();
    } else {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"custom","id":"f0000000","parentId":"10000001","data":"other writer"})
        )
        .unwrap();
    }
    adapter
        .start_turn(
            &session.id,
            &Id::new("stale").unwrap(),
            "must not be sent",
            session.directory.as_ref().unwrap(),
        )
        .await
        .unwrap();
    assert!(matches!(
        event(&mut events).await,
        Event::Unconfirmed {
            status: TurnStatus::Failed,
            ..
        }
    ));
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    assert_eq!(
        fixture
            .commands()
            .iter()
            .filter(|command| *command == "prompt")
            .count(),
        1
    );
    complete_turn(&adapter, &mut events, &session, "reopened").await;
    assert!(adapter.release(&session.id).await.unwrap());
}

#[tokio::test]
async fn stop_waits_for_settled_and_releases_the_exact_turn() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.cwd).await.unwrap().unwrap();
    let cwd = session.directory.as_ref().unwrap();
    let public_id = Id::new("public-turn").unwrap();
    let start = adapter
        .start_turn(&session.id, &public_id, "wait for stop", cwd)
        .await
        .unwrap();
    assert!(matches!(start, StartOutcome::Reported));
    let Event::Started { turn, .. } = event(&mut events).await else {
        panic!("expected a confirmed Pi turn");
    };
    assert_eq!(turn.public_hint, Some(public_id));
    assert_eq!(
        adapter.interrupt(&session.id, "another-turn").await,
        Err(Error::Missing)
    );
    assert!(!adapter.release(&session.id).await.unwrap());
    adapter
        .interrupt(&session.id, &turn.native_id)
        .await
        .unwrap();
    assert!(matches!(
        event(&mut events).await,
        Event::Finished { turn: observed, status: TurnStatus::Stopped, .. } if observed == turn
    ));
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    assert_eq!(
        fixture.commands(),
        ["get_state", "prompt", "get_entries", "abort"]
    );
    complete_turn(&adapter, &mut events, &session, "after-stop").await;
    let processes = fixture.processes();
    assert_eq!(processes.len(), 2);
    assert_ne!(processes[0], processes[1]);
    assert!(adapter.release(&session.id).await.unwrap());
}

#[tokio::test]
async fn premature_eof_is_unknown_and_never_reissues_the_prompt() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.cwd).await.unwrap().unwrap();
    let cwd = session.directory.unwrap();
    let public_id = Id::new("public-turn").unwrap();
    adapter
        .start_turn(&session.id, &public_id, "simulate premature exit", &cwd)
        .await
        .unwrap();
    let Event::Started { turn, .. } = event(&mut events).await else {
        panic!("expected a confirmed Pi turn");
    };
    assert_eq!(turn.public_hint, Some(public_id));
    assert!(matches!(
        event(&mut events).await,
        Event::Finished { turn: observed, status: TurnStatus::Unknown, .. } if observed == turn
    ));
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    assert_eq!(fixture.commands(), ["get_state", "prompt", "get_entries"]);
}

#[tokio::test]
async fn resumes_using_the_tail_cursor_even_when_history_exceeds_the_rpc_frame_limit() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let cwd = fixture.cwd.canonicalize().unwrap();
    let id = Uuid::new_v4();
    let text = "x".repeat(1024 * 1024);
    let entries = (1..=9)
        .map(|index| {
            json!({"type":"custom", "id":format!("{index:08x}"),
            "parentId": if index > 1 { Some(format!("{:08x}", index - 1)) } else { None },
            "customType":"fixture", "data":text})
        })
        .collect::<Vec<_>>();
    let path = fixture.write(id, &cwd, &entries);
    assert!(path.metadata().unwrap().len() > 8 * 1024 * 1024);
    let id = id.to_string();
    adapter
        .start_turn(
            &id,
            &Id::new("large-history").unwrap(),
            "wait for stop",
            &cwd,
        )
        .await
        .unwrap();
    let Event::Started { turn, .. } = event(&mut events).await else {
        panic!("expected a confirmed turn after large history");
    };
    adapter.interrupt(&id, &turn.native_id).await.unwrap();
    assert!(matches!(
        event(&mut events).await,
        Event::Finished {
            status: TurnStatus::Stopped,
            ..
        }
    ));
    assert_eq!(
        fixture.commands(),
        [
            "get_state",
            "get_entries:00000009",
            "prompt",
            "get_entries:00000009",
            "abort"
        ]
    );
}

#[tokio::test]
async fn retry_disconnect_preserves_only_the_latest_partial_reply() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.cwd).await.unwrap().unwrap();
    adapter
        .start_turn(
            &session.id,
            &Id::new("retry").unwrap(),
            "retry then disconnect",
            &session.directory.unwrap(),
        )
        .await
        .unwrap();
    let mut text = String::new();
    loop {
        match event(&mut events).await {
            Event::Started { .. } => {}
            Event::Item { item, .. } => {
                let TimelineItem::Assistant {
                    text: replacement, ..
                } = item.projection
                else {
                    panic!("expected assistant item");
                };
                text = replacement;
            }
            Event::Text { text: delta, .. } => text.push_str(&delta),
            Event::Finished { status, .. } => {
                assert_eq!(status, TurnStatus::Unknown);
                break;
            }
            _ => panic!("unexpected retry event"),
        }
    }
    assert_eq!(text, "latest attempt");
    assert_eq!(fixture.commands(), ["get_state", "prompt", "get_entries"]);
}

#[test]
fn tail_accepts_header_only_history_and_rejects_an_incomplete_last_entry() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    let path = fixture.write(id, &fixture.cwd, &[]);
    let directory = fixture.directory();
    assert!(
        directory
            .locate(id)
            .unwrap()
            .last_entry()
            .unwrap()
            .is_none()
    );
    use std::io::Write as _;
    write!(
        fs::OpenOptions::new().append(true).open(path).unwrap(),
        "{{\"id\":\"deadbeef\""
    )
    .unwrap();
    assert!(matches!(
        directory.locate(id).unwrap().last_entry(),
        Err(Error::Unavailable)
    ));
}

#[test]
fn history_drops_failed_reply_when_the_last_retry_has_no_public_text() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    fixture.write(id, &fixture.cwd, &[
        json!({"type":"message","id":"00000001","parentId":null,"message":{"role":"user","content":"ask"}}),
        json!({"type":"message","id":"00000002","parentId":"00000001","message":{"role":"assistant","stopReason":"error","content":"failed attempt"}}),
        json!({"type":"message","id":"00000003","parentId":"00000002","message":{"role":"assistant","stopReason":"stop","content":[]}}),
    ]);
    let history = fixture.directory().read(id).unwrap();
    let turn = &history.turns[0];
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.items.len(), 1);
    assert!(matches!(
        turn.items[0].projection,
        TimelineItem::User { .. }
    ));
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn reads_the_native_leaf_only_with_stable_turn_and_item_keys() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    fixture.write(id, &fixture.cwd.canonicalize().unwrap(), &[
        json!({"type":"message","id":"10000000","parentId":null,"message":{"role":"user","content":"first"}}),
        json!({"type":"message","id":"20000000","parentId":"10000000","message":{"role":"assistant","model":"fixture-abandoned","stopReason":"stop","content":[{"type":"text","text":"old branch"}]}}),
        json!({"type":"message","id":"30000000","parentId":"10000000","message":{"role":"assistant","model":"fixture-active","stopReason":"stop","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"active branch"}]}}),
    ]);
    let native = fixture.directory().read(id).ok().unwrap();
    assert_eq!(native.turns.len(), 1);
    let turn = &native.turns[0];
    assert_eq!(turn.identity.native_id, "10000000");
    assert_eq!(turn.model.as_ref().map(Id::as_str), Some("fixture-active"));
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.items.len(), 2);
    assert_eq!(turn.items[1].key.value, "10000000");
    assert!(
        matches!(&turn.items[1].projection, TimelineItem::Assistant { text, .. } if text == "active branch")
    );
}

#[test]
fn history_projects_tool_status_without_payload_or_abandoned_branch() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    fixture.write(id, &fixture.cwd, &[
        json!({"type":"message","id":"10000000","parentId":null,"message":{"role":"user","content":"test"}}),
        json!({"type":"message","id":"20000000","parentId":"10000000","message":{"role":"assistant","content":[{"type":"toolCall","id":"abandoned","name":"bash"}]}}),
        json!({"type":"message","id":"30000000","parentId":"10000000","message":{"role":"assistant","content":[{"type":"toolCall","id":"read-abc","name":"read","arguments":{"path":"/private/secret"}}]}}),
        json!({"type":"message","id":"40000000","parentId":"30000000","message":{"role":"toolResult","toolCallId":"read-abc","isError":false,"content":"private result"}}),
        json!({"type":"message","id":"50000000","parentId":"40000000","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"done"}]}}),
    ]);
    let history = fixture.directory().read(id).unwrap();
    assert_eq!(history.turns.len(), 1);
    let turn = &history.turns[0];
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.items.len(), 3);
    assert!(matches!(
        &turn.items[1].projection,
        TimelineItem::Tool { tool_kind, status: TextStatus::Completed, text: None, exit_code: None, .. }
            if tool_kind == "read"
    ));
    assert!(
        matches!(&turn.items[2].projection, TimelineItem::Assistant { text, .. } if text == "done")
    );
}

#[test]
fn restricts_history_to_workspace_and_rejects_symlinked_transcripts() {
    let fixture = Fixture::new();
    let foreign_id = Uuid::new_v4();
    let foreign = fixture.write(foreign_id, &fixture.root, &[]);
    let alias_id = Uuid::new_v4();
    std::os::unix::fs::symlink(
        foreign,
        fixture
            .sessions
            .join(format!("2026-01-01T00-00-00_{alias_id}.jsonl")),
    )
    .unwrap();
    let directory = fixture.directory();
    assert!(matches!(directory.read(foreign_id), Err(Error::Missing)));
    assert!(matches!(directory.read(alias_id), Err(Error::Unavailable)));
    assert!(directory.list(false, None, 10).unwrap().sessions.is_empty());
}
