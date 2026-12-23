use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};

use omuvo_agent_core::StartOutcome;
use omuvo_protocol::{Id, TextStatus, TimelineItem, TurnStatus};
use serde_json::{Value, json};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

use super::{ClaudeAdapter, Error, Event, history::project_key};

struct Fixture {
    root: PathBuf,
    config: PathBuf,
    workspace: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("omuvo-claude-adapter-{}", Uuid::new_v4()));
        let config = root.join("config");
        let workspace = root.join("workspace");
        fs::create_dir_all(config.join("projects")).unwrap();
        fs::create_dir(&workspace).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let fixture = Self {
            root,
            config,
            workspace,
        };
        let executable = fixture.root.join("claude");
        fs::write(&executable, include_str!("../fixtures/claude.mjs")).unwrap();
        fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
        fixture
    }

    async fn open(&self) -> (ClaudeAdapter, mpsc::Receiver<Event>) {
        ClaudeAdapter::open_with_config(
            &self.root.join("claude"),
            &self.workspace,
            self.config.clone(),
        )
        .await
        .unwrap()
    }

    fn transcript(&self, cwd: &Path, id: Uuid, records: &[Value]) -> PathBuf {
        let directory = self.config.join("projects").join(project_key(cwd));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("{id}.jsonl"));
        let contents = records
            .iter()
            .map(|record| format!("{record}\n"))
            .collect::<String>();
        fs::write(&path, contents).unwrap();
        path
    }

    fn process_ids(&self, filename: &str) -> Vec<u32> {
        fs::read_to_string(self.config.join(filename))
            .unwrap()
            .lines()
            .map(|pid| pid.parse().unwrap())
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn user(cwd: &Path, id: Uuid, text: &str) -> Value {
    json!({
        "type": "user",
        "uuid": Uuid::new_v4().to_string(),
        "sessionId": id.to_string(),
        "cwd": cwd,
        "timestamp": "2026-12-22T00:00:00Z",
        "message": {"role": "user", "content": text},
    })
}

#[tokio::test]
async fn history_projects_only_tool_status_from_the_continued_branch() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    let prompt = user(&fixture.workspace, id, "test");
    let call = Uuid::new_v4().to_string();
    let outcome = Uuid::new_v4().to_string();
    let reply = Uuid::new_v4().to_string();
    let session = id.to_string();
    let mut continuation = user(&fixture.workspace, id, "next");
    continuation["parentUuid"] = json!(reply);
    let continuation_id = continuation["uuid"].clone();
    fixture.transcript(&fixture.workspace, id, &[
        prompt.clone(),
        json!({"type":"assistant","uuid":call,"parentUuid":prompt["uuid"],"sessionId":session,"message":{"role":"assistant","content":[{"type":"tool_use","id":"read-abc","name":"Read","input":{"file_path":"/private/secret"}}]}}),
        json!({"type":"user","uuid":outcome,"parentUuid":call,"sessionId":session,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"read-abc","is_error":true,"content":"private result"}]}}),
        json!({"type":"assistant","uuid":reply,"parentUuid":outcome,"sessionId":session,"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":prompt["uuid"],"sessionId":session,"message":{"role":"assistant","content":[{"type":"tool_use","id":"abandoned","name":"Bash","input":{"command":"secret command"}}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":prompt["uuid"],"sessionId":session,"isApiErrorMessage":true,"message":{"role":"assistant","content":[{"type":"text","text":"abandoned error"}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":prompt["uuid"],"sessionId":session,"message":{"role":"assistant","content":[{"type":"text","text":"abandoned answer"}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":reply,"sessionId":session,"isSidechain":true,"message":{"role":"assistant","content":[{"type":"tool_use","id":"subagent","name":"Read"}]}}),
        continuation,
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":reply,"sessionId":session,"message":{"role":"assistant","content":[{"type":"tool_use","id":"older-branch","name":"Read"}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":continuation_id,"sessionId":Uuid::new_v4().to_string(),"message":{"role":"assistant","content":[{"type":"tool_use","id":"different-session","name":"Read"}]}}),
    ]);
    let (adapter, _) = fixture.open().await;
    let history = adapter.read(&id.to_string()).await.unwrap();
    assert_eq!(history.turns.len(), 2);
    assert_eq!(history.turns[0].status, TurnStatus::Completed);
    assert!(!history.turns[0].allows_text_continuation);
    assert!(history.turns[1].allows_text_continuation);
    let items = &history.turns[0].items;
    assert_eq!(items.len(), 3);
    assert!(matches!(
        &items[1].projection,
        TimelineItem::Tool { tool_kind, status: TextStatus::Failed, text: None, exit_code: None, .. }
            if tool_kind == "read"
    ));
    assert!(matches!(&items[2].projection, TimelineItem::Assistant { text, .. } if text == "done"));
}

#[tokio::test]
async fn history_keeps_resumed_branch_without_projecting_its_synthetic_placeholder() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    let session = id.to_string();
    let first = user(&fixture.workspace, id, "first");
    let original_reply = json!({
        "type": "assistant", "uuid": Uuid::new_v4().to_string(), "sessionId": session,
        "parentUuid": first["uuid"],
        "message": {"role": "assistant", "model": "fixture-first", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": "original reply"}]}
    });
    let mut interrupted = user(&fixture.workspace, id, "interrupted");
    interrupted["parentUuid"] = original_reply["uuid"].clone();
    let placeholder = json!({
        "type": "assistant", "uuid": Uuid::new_v4().to_string(), "sessionId": session,
        "parentUuid": interrupted["uuid"], "isApiErrorMessage": false,
        "message": {"role": "assistant", "model": "<synthetic>", "stop_reason": "stop_sequence",
            "content": [{"type": "text", "text": "No response requested."}]}
    });
    let sibling = json!({
        "type": "assistant", "uuid": Uuid::new_v4().to_string(), "sessionId": session,
        "parentUuid": interrupted["uuid"],
        "message": {"role": "assistant", "model": "fixture-abandoned", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": "abandoned reply"}]}
    });
    let mut resumed = user(&fixture.workspace, id, "resumed");
    resumed["parentUuid"] = placeholder["uuid"].clone();
    let actual_reply = json!({
        "type": "assistant", "uuid": Uuid::new_v4().to_string(), "sessionId": session,
        "parentUuid": resumed["uuid"], "isApiErrorMessage": false,
        "message": {"role": "assistant", "model": "fixture", "stop_reason": "stop_sequence",
            "content": [{"type": "text", "text": "No response requested."}]}
    });
    let mut failed = user(&fixture.workspace, id, "failed");
    failed["parentUuid"] = actual_reply["uuid"].clone();
    let mut failure = placeholder.clone();
    failure["uuid"] = json!(Uuid::new_v4().to_string());
    failure["parentUuid"] = failed["uuid"].clone();
    failure["isApiErrorMessage"] = json!(true);

    fixture.transcript(
        &fixture.workspace,
        id,
        &[
            first,
            original_reply,
            interrupted,
            placeholder,
            sibling,
            resumed,
            actual_reply,
            failed,
            failure,
        ],
    );
    let (adapter, _) = fixture.open().await;
    let history = adapter.read(&session).await.unwrap();
    assert_eq!(
        history
            .turns
            .iter()
            .map(|turn| turn.model.as_ref().map(Id::as_str))
            .collect::<Vec<_>>(),
        [Some("fixture-first"), None, Some("fixture"), None],
    );
    assert_eq!(
        history
            .turns
            .iter()
            .map(|turn| turn.status)
            .collect::<Vec<_>>(),
        [
            TurnStatus::Completed,
            TurnStatus::Unknown,
            TurnStatus::Completed,
            TurnStatus::Failed
        ],
    );
    assert!(matches!(
        &history.turns[0].items[1].projection,
        TimelineItem::Assistant { text, .. } if text == "original reply"
    ));
    assert_eq!(history.turns[1].items.len(), 1);
    assert!(history.turns[1].allows_text_continuation);
    assert!(matches!(
        &history.turns[2].items[1].projection,
        TimelineItem::Assistant { text, .. } if text == "No response requested."
    ));
    assert_eq!(history.turns[3].items.len(), 1);
}

#[tokio::test]
async fn hidden_terminal_closes_history_without_projecting_private_text() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    let prompt = user(&fixture.workspace, id, "test");
    fixture.transcript(&fixture.workspace, id, &[
        prompt.clone(),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":prompt["uuid"],"sessionId":id.to_string(),"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"private"}]}}),
    ]);
    let (adapter, _) = fixture.open().await;
    let history = adapter.read(&id.to_string()).await.unwrap();
    assert_eq!(history.turns.len(), 1);
    assert_eq!(history.turns[0].status, TurnStatus::Completed);
    assert_eq!(history.turns[0].items.len(), 1);
    assert!(matches!(
        history.turns[0].items[0].projection,
        TimelineItem::User { .. }
    ));
}

#[tokio::test]
async fn later_nonterminal_output_keeps_history_unknown() {
    let fixture = Fixture::new();
    let id = Uuid::new_v4();
    let prompt = user(&fixture.workspace, id, "test");
    let first = Uuid::new_v4().to_string();
    fixture.transcript(&fixture.workspace, id, &[
        prompt.clone(),
        json!({"type":"assistant","uuid":first,"parentUuid":prompt["uuid"],"sessionId":id.to_string(),"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"first fragment"}]}}),
        json!({"type":"assistant","uuid":Uuid::new_v4().to_string(),"parentUuid":first,"sessionId":id.to_string(),"message":{"role":"assistant","stop_reason":"max_tokens","content":[{"type":"thinking","thinking":"private"}]}}),
    ]);
    let (adapter, _) = fixture.open().await;
    let history = adapter.read(&id.to_string()).await.unwrap();
    assert_eq!(history.turns[0].status, TurnStatus::Unknown);
    assert!(matches!(
        &history.turns[0].items[1].projection,
        TimelineItem::Assistant { text, status: TextStatus::Unknown, .. }
            if text == "first fragment"
    ));
}

async fn event(events: &mut mpsc::Receiver<Event>) -> Event {
    timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap()
}

fn turn_id() -> Id {
    Id::new(Uuid::new_v4().to_string()).unwrap()
}

async fn completed(events: &mut mpsc::Receiver<Event>, id: &Id, expected: &str) {
    assert!(
        matches!(event(events).await, Event::Started { turn, .. } if turn.public_hint.as_ref() == Some(id))
    );
    assert!(
        matches!(event(events).await, Event::Item { turn, .. } if turn.public_hint.as_ref() == Some(id))
    );
    assert!(
        matches!(event(events).await, Event::Text { turn, text, .. } if turn.public_hint.as_ref() == Some(id) && text == expected)
    );
    assert!(
        matches!(event(events).await, Event::Finished { turn, status: TurnStatus::Completed, .. } if turn.public_hint.as_ref() == Some(id))
    );
}

#[tokio::test]
async fn new_turn_streams_then_resumes_the_original_session_after_reopening() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.workspace).await.unwrap().unwrap();
    assert!(adapter.read(&session.id).await.unwrap().turns.is_empty());
    let turn = turn_id();
    let started = adapter
        .start_turn(&session.id, &turn, "first", &fixture.workspace)
        .await
        .unwrap();
    assert!(matches!(started, StartOutcome::Dispatched { .. }));
    assert!(matches!(
        event(&mut events).await,
        Event::Started { session_id, turn: identity, user: Some(item) }
            if session_id == session.id && identity.public_hint == Some(turn.clone())
                && matches!(&item.projection, TimelineItem::User { text, .. } if text == "first")
    ));
    assert!(matches!(event(&mut events).await, Event::Item { .. }));
    assert!(matches!(event(&mut events).await, Event::Text { text, .. } if text == "new turn"));
    assert!(matches!(
        event(&mut events).await,
        Event::Finished {
            status: TurnStatus::Completed,
            ..
        }
    ));
    let history = adapter.read(&session.id).await.unwrap();
    assert_eq!(history.turns.len(), 1);
    assert_eq!(history.turns[0].identity.public_hint.as_ref(), Some(&turn));
    assert!(matches!(
        &history.turns[0].items[0].projection,
        TimelineItem::User { text, .. } if text == "first"
    ));
    assert!(matches!(
        &history.turns[0].items[1].projection,
        TimelineItem::Assistant { text, .. } if text == "new turn"
    ));
    assert_eq!(history.turns[0].status, TurnStatus::Completed);
    let running = fixture.process_ids("fixture-pids");
    assert_eq!(running.len(), 1);
    assert!(adapter.is_loaded(&session.id).await.unwrap());

    let second = turn_id();
    adapter
        .start_turn(&session.id, &second, "late", &fixture.workspace)
        .await
        .unwrap();
    completed(&mut events, &second, "reused turn").await;
    assert_eq!(fixture.process_ids("fixture-pids"), running);
    assert_eq!(
        adapter.interrupt(&session.id, turn.as_str()).await,
        Err(Error::Missing)
    );
    assert!(adapter.release(&session.id).await.unwrap());
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    assert_eq!(fixture.process_ids("fixture-exits"), running);
    drop(adapter);

    let (adapter, mut events) = fixture.open().await;
    let list = adapter.list(false, None, 1).await.unwrap();
    assert_eq!(list.sessions[0].id, session.id);
    assert!(list.next_cursor.is_none());
    let restored = adapter.read(&session.id).await.unwrap();
    assert_eq!(restored.turns.len(), 2);
    assert_eq!(restored.turns[0].items.len(), 2);
    assert!(matches!(
        &restored.turns[0].items[1].projection,
        TimelineItem::Assistant { text, .. } if text == "new turn"
    ));
    adapter
        .resume(&session.id, &fixture.workspace)
        .await
        .unwrap();
    let turn = turn_id();
    adapter
        .start_turn(&session.id, &turn, "second", &fixture.workspace)
        .await
        .unwrap();
    assert!(matches!(event(&mut events).await, Event::Started { .. }));
    assert!(matches!(event(&mut events).await, Event::Item { .. }));
    assert!(matches!(event(&mut events).await, Event::Text { text, .. } if text == "resumed turn"));
    assert!(matches!(
        event(&mut events).await,
        Event::Finished { session_id, turn: identity, status: TurnStatus::Completed }
            if session_id == session.id && identity.public_hint == Some(turn)
    ));
    assert_eq!(adapter.read(&session.id).await.unwrap().turns.len(), 3);
    let all = fixture.process_ids("fixture-pids");
    assert_eq!(all.len(), 2);
    assert_ne!(all[0], all[1]);
    assert!(adapter.release(&session.id).await.unwrap());
}

#[tokio::test]
async fn probes_lists_scoped_older_histories_and_rejects_symbolic_transcripts() {
    let fixture = Fixture::new();
    let nested = fixture.workspace.join("nested");
    let out_of_scope = fixture.workspace.with_file_name("workspace-another");
    fs::create_dir(&nested).unwrap();
    fs::create_dir(&out_of_scope).unwrap();
    let session = Uuid::new_v4();
    let nested_session = Uuid::new_v4();
    let foreign = Uuid::new_v4();
    fixture.transcript(
        &fixture.workspace,
        session,
        &[user(&fixture.workspace, session, "local")],
    );
    fixture.transcript(
        &nested,
        nested_session,
        &[user(&nested, nested_session, "nested")],
    );
    let outside = fixture.transcript(
        &out_of_scope,
        foreign,
        &[user(&out_of_scope, foreign, "private")],
    );
    let link_id = Uuid::new_v4();
    let linked = fixture
        .config
        .join("projects")
        .join(project_key(&fixture.workspace))
        .join(format!("{link_id}.jsonl"));
    symlink(outside, linked).unwrap();

    let (adapter, _) = fixture.open().await;
    let first = adapter.list(false, None, 1).await.unwrap();
    let second = adapter
        .list(false, first.next_cursor.as_deref(), 1)
        .await
        .unwrap();
    let mut ids = [first.sessions[0].id.clone(), second.sessions[0].id.clone()];
    ids.sort();
    let mut expected = [session.to_string(), nested_session.to_string()];
    expected.sort();
    assert_eq!(ids, expected);
    assert!(second.next_cursor.is_none());
    assert!(adapter.read(&foreign.to_string()).await.is_err());
    assert!(adapter.read(&link_id.to_string()).await.is_err());
    assert!(matches!(
        adapter
            .resume(&nested_session.to_string(), &fixture.workspace)
            .await,
        Err(Error::InvalidRequest)
    ));
    assert!(matches!(
        adapter
            .start_turn(
                &nested_session.to_string(),
                &turn_id(),
                "wrong directory",
                &fixture.workspace,
            )
            .await,
        Err(Error::InvalidRequest)
    ));
}

#[tokio::test]
async fn stop_is_scoped_to_the_active_native_turn() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.workspace).await.unwrap().unwrap();
    let turn = turn_id();
    adapter
        .start_turn(&session.id, &turn, "wait", &fixture.workspace)
        .await
        .unwrap();
    assert!(matches!(event(&mut events).await, Event::Started { .. }));
    assert!(!adapter.release(&session.id).await.unwrap());
    assert!(matches!(
        adapter
            .start_turn(&session.id, &turn_id(), "duplicate", &fixture.workspace)
            .await,
        Err(Error::Busy)
    ));
    assert_eq!(
        adapter
            .interrupt(&session.id, &Uuid::new_v4().to_string())
            .await,
        Err(Error::Missing)
    );
    adapter.interrupt(&session.id, turn.as_str()).await.unwrap();
    assert!(matches!(
        event(&mut events).await,
        Event::Finished {
            status: TurnStatus::Stopped,
            ..
        }
    ));
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
    let replacement = turn_id();
    adapter
        .start_turn(&session.id, &replacement, "continue", &fixture.workspace)
        .await
        .unwrap();
    completed(&mut events, &replacement, "resumed turn").await;
    let pids = fixture.process_ids("fixture-pids");
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[0], pids[1]);
    assert!(adapter.release(&session.id).await.unwrap());
}

#[tokio::test]
async fn unknown_and_early_rejected_launches_are_unconfirmed() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    for (message, expected) in [
        ("reject", TurnStatus::Failed),
        ("wrong-id", TurnStatus::Unknown),
        ("oversized-frame", TurnStatus::Unknown),
        ("no-terminal", TurnStatus::Unknown),
    ] {
        let session = adapter.create(&fixture.workspace).await.unwrap().unwrap();
        let turn = turn_id();
        adapter
            .start_turn(&session.id, &turn, message, &fixture.workspace)
            .await
            .unwrap();
        assert!(matches!(
            event(&mut events).await,
            Event::Unconfirmed { session_id, turn: identity, status }
                if session_id == session.id && identity.public_hint == Some(turn) && status == expected
        ));
        assert!(!adapter.is_loaded(&session.id).await.unwrap());
    }
    assert_eq!(fixture.process_ids("fixture-pids").len(), 4);
}
