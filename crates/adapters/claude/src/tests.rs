use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};

use omuvo_protocol::TurnStatus;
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

async fn event(events: &mut mpsc::Receiver<Event>) -> Event {
    timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn new_turn_streams_then_resumes_the_original_session_after_reopening() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    let session = adapter.create(&fixture.workspace).await.unwrap();
    assert!(adapter.read(&session.id).await.unwrap().turns.is_empty());
    let turn = Uuid::new_v4().to_string();
    let started = adapter
        .start_turn(&session.id, &turn, "first", &fixture.workspace)
        .await
        .unwrap();
    assert_eq!(started.status, Some(TurnStatus::Starting));
    assert!(matches!(
        event(&mut events).await,
        Event::Started { session_id, turn_id } if session_id == session.id && turn_id == turn
    ));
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
    assert_eq!(history.turns[0].id, turn);
    assert_eq!(history.turns[0].user.as_deref(), Some("first"));
    assert_eq!(history.turns[0].assistant.as_deref(), Some("new turn"));
    assert_eq!(history.turns[0].status, TurnStatus::Completed);
    drop(adapter);

    let (adapter, mut events) = fixture.open().await;
    let list = adapter.list(false, None, 1).await.unwrap();
    assert_eq!(list.sessions[0].id, session.id);
    assert!(list.next_cursor.is_none());
    let restored = adapter.read(&session.id).await.unwrap();
    assert_eq!(restored.turns.len(), 1);
    assert_eq!(restored.turns[0].assistant.as_deref(), Some("new turn"));
    adapter
        .resume(&session.id, &fixture.workspace)
        .await
        .unwrap();
    let turn = Uuid::new_v4().to_string();
    adapter
        .start_turn(&session.id, &turn, "second", &fixture.workspace)
        .await
        .unwrap();
    assert!(matches!(event(&mut events).await, Event::Started { .. }));
    assert!(matches!(event(&mut events).await, Event::Text { text, .. } if text == "resumed turn"));
    assert!(matches!(
        event(&mut events).await,
        Event::Finished { session_id, turn_id, status: TurnStatus::Completed }
            if session_id == session.id && turn_id == turn
    ));
    assert_eq!(adapter.read(&session.id).await.unwrap().turns.len(), 2);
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
                &Uuid::new_v4().to_string(),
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
    let session = adapter.create(&fixture.workspace).await.unwrap();
    let turn = Uuid::new_v4().to_string();
    adapter
        .start_turn(&session.id, &turn, "wait", &fixture.workspace)
        .await
        .unwrap();
    assert!(matches!(event(&mut events).await, Event::Started { .. }));
    assert!(matches!(
        adapter
            .start_turn(
                &session.id,
                &Uuid::new_v4().to_string(),
                "duplicate",
                &fixture.workspace
            )
            .await,
        Err(Error::Busy)
    ));
    assert_eq!(
        adapter
            .interrupt(&session.id, &Uuid::new_v4().to_string())
            .await,
        Err(Error::Missing)
    );
    adapter.interrupt(&session.id, &turn).await.unwrap();
    assert!(matches!(
        event(&mut events).await,
        Event::Finished {
            status: TurnStatus::Stopped,
            ..
        }
    ));
    assert!(!adapter.is_loaded(&session.id).await.unwrap());
}

#[tokio::test]
async fn unknown_and_early_rejected_launches_are_unconfirmed() {
    let fixture = Fixture::new();
    let (adapter, mut events) = fixture.open().await;
    for (message, expected) in [
        ("reject", TurnStatus::Failed),
        ("wrong-id", TurnStatus::Unknown),
        ("oversized-frame", TurnStatus::Unknown),
    ] {
        let session = adapter.create(&fixture.workspace).await.unwrap();
        let turn = Uuid::new_v4().to_string();
        adapter
            .start_turn(&session.id, &turn, message, &fixture.workspace)
            .await
            .unwrap();
        assert!(matches!(
            event(&mut events).await,
            Event::Unconfirmed { session_id, turn_id, status }
                if session_id == session.id && turn_id == turn && status == expected
        ));
    }
}
