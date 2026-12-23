#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use omuvo_protocol::{
    Change, ErrorReason, Event, Id, Message, ResetReason, Response, ResponseResult,
    SessionListResult, SessionSnapshot, SessionSubscribeResult, SubscriptionView, TimelineItem,
    TurnStatus, decode_message,
};
use omuvo_runtime::{Access, Connection, Runtime};
use serde_json::{Value, json};
use tokio::{sync::mpsc, time::timeout};

struct Fixture {
    root: PathBuf,
    executable: PathBuf,
    inside: PathBuf,
    data: PathBuf,
    journal: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("omuvo-history-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let inside = root.join("inside");
        let outside = root.join("outside");
        fs::create_dir(&inside).unwrap();
        fs::create_dir(&outside).unwrap();
        let data = root.join("data.json");
        let journal = root.join("journal");
        let executable = root.join("codex");
        fs::write(
            &data,
            json!([
                { "id": "outside", "cwd": outside, "preview": "Outside", "turns": [] },
                { "id": "inside", "cwd": inside, "preview": "Inside", "updatedAt": 1700000000,
                  "turns": [{ "id": "existing", "status": "completed", "items": [
                    { "id": "initial", "type": "agentMessage", "text": "initial content" }
                  ] }] }
            ])
            .to_string(),
        )
        .unwrap();
        fs::write(
            &executable,
            include_str!("fixtures/history-access.mjs")
                .replace("__OMUVO_DATA__", &json!(data).to_string())
                .replace("__OMUVO_JOURNAL__", &json!(journal).to_string()),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            root,
            executable,
            inside,
            data,
            journal,
        }
    }

    async fn runtime(&self, workspace: &Path, state: &str) -> Runtime {
        Runtime::open(&self.executable, workspace, &self.root.join(state))
            .await
            .unwrap()
    }

    fn edit_turns(&self, edit: impl FnOnce(&mut Vec<Value>)) {
        let mut data: Value = serde_json::from_slice(&fs::read(&self.data).unwrap()).unwrap();
        edit(data[1]["turns"].as_array_mut().unwrap());
        fs::write(&self.data, data.to_string()).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

struct Peer {
    connection: Connection,
    events: mpsc::Receiver<Message>,
}

impl Peer {
    async fn connect(runtime: &Runtime, access: Access) -> Self {
        let (connection, events) = runtime.connect("history", access).unwrap();
        let mut peer = Self { connection, events };
        peer.call(
            "Protocol.hello",
            json!({ "supportedVersions": ["1"], "requestedCapabilities": [
                "Session.list", "Session.subscribe", "Operation.get", "Turn.start"
            ] }),
            false,
        )
        .await;
        peer
    }

    async fn request(&mut self, method: &str, params: Value, writes: bool) -> Response {
        let request_id = uuid::Uuid::new_v4().to_string();
        let mut frame = json!({
            "kind": "request", "requestId": request_id, "method": method, "params": params
        });
        if writes {
            frame["operationId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let Message::Request(request) = decode_message(frame.to_string().as_bytes()).unwrap()
        else {
            unreachable!();
        };
        assert!(self.connection.request(request).await);
        timeout(Duration::from_secs(5), async {
            loop {
                if let Message::Response(response) = self.events.recv().await.unwrap() {
                    let id = match &response {
                        Response::Success(reply) => &reply.request_id,
                        Response::Error(reply) => &reply.request_id,
                    };
                    if id.as_str() == request_id {
                        return response;
                    }
                }
            }
        })
        .await
        .unwrap()
    }

    async fn call(&mut self, method: &str, params: Value, writes: bool) -> ResponseResult {
        match self.request(method, params, writes).await {
            Response::Success(reply) => reply.result,
            Response::Error(reply) => panic!("{method}: {:?}", reply.error),
        }
    }

    async fn list(&mut self, limit: usize) -> SessionListResult {
        let ResponseResult::SessionList(result) = self
            .call("Session.list", json!({ "limit": limit }), false)
            .await
        else {
            panic!("session list");
        };
        result
    }

    async fn subscribe(&mut self, params: Value) -> SessionSubscribeResult {
        let ResponseResult::Subscribe(result) = self.call("Session.subscribe", params, false).await
        else {
            panic!("session subscription");
        };
        result
    }

    async fn changes(&mut self, predicate: impl Fn(&Change) -> bool) -> Vec<Change> {
        self.event(predicate).await.data.changes
    }

    async fn event(&mut self, predicate: impl Fn(&Change) -> bool) -> Event {
        timeout(Duration::from_secs(5), async {
            loop {
                if let Message::Event(event) = self.events.recv().await.unwrap()
                    && event.data.changes.iter().any(&predicate)
                {
                    return event;
                }
            }
        })
        .await
        .unwrap()
    }
}

fn snapshot(subscription: SessionSubscribeResult) -> SessionSnapshot {
    let SubscriptionView::Snapshot { snapshot, .. } = subscription.view else {
        panic!("session snapshot");
    };
    *snapshot
}

async fn send(peer: &mut Peer, session: &Id, revision: &Id) -> Response {
    peer.request(
        "Turn.start",
        json!({ "sessionId": session, "expectedRevision": revision, "text": "fixture" }),
        true,
    )
    .await
}

#[tokio::test]
async fn history_uses_one_workspace_scope_for_lists_and_known_ids() {
    let fixture = Fixture::new();
    let broad = fixture.runtime(&fixture.root, "state").await;
    let mut observer = Peer::connect(&broad, Access::Observe).await;
    let listed = observer.list(8).await;
    let outside = listed
        .sessions
        .iter()
        .find(|session| session.title == "Outside")
        .unwrap()
        .session_id
        .clone();
    drop(observer);
    drop(broad);

    let narrow = fixture.runtime(&fixture.inside, "state").await;
    let mut observer = Peer::connect(&narrow, Access::Observe).await;
    let listed = observer.list(1).await;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].title, "Inside");
    let Response::Error(error) = observer
        .request("Session.subscribe", json!({ "sessionId": outside }), false)
        .await
    else {
        panic!("out-of-scope history must stay private");
    };
    assert_eq!(
        error.error.details.unwrap().reason,
        ErrorReason::SessionMissing
    );
}

#[tokio::test]
async fn idle_history_drift_revises_subscribers_and_forces_cold_native_resume() {
    let fixture = Fixture::new();
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let mut controller = Peer::connect(&runtime, Access::Control).await;
    let session = controller.list(8).await.sessions[0].session_id.clone();
    let initial = snapshot(controller.subscribe(json!({ "sessionId": session })).await);
    assert!(matches!(
        send(&mut controller, &session, &initial.revision).await,
        Response::Success(_)
    ));
    let sent = controller.changes(|change| matches!(change, Change::TurnSet { turn, .. } if turn.status == TurnStatus::Completed)).await;
    let previous_revision = sent
        .into_iter()
        .find_map(|change| match change {
            Change::TurnSet { revision, .. } => Some(revision),
            _ => None,
        })
        .unwrap();
    fixture.edit_turns(|turns| {
        turns.last_mut().unwrap()["items"][0]["id"] = json!("history-user-id");
    });
    let mut observer = Peer::connect(&runtime, Access::Observe).await;
    let unchanged = observer.subscribe(json!({ "sessionId": session })).await;
    let cursor = unchanged.cursor.clone();
    assert_eq!(snapshot(unchanged).revision, previous_revision);
    fixture.edit_turns(|turns| {
        turns[0]["items"][0]["text"] = json!("edited externally");
    });
    let Response::Error(stale) = send(&mut controller, &session, &previous_revision).await else {
        panic!("a draft written against the old revision must be rejected");
    };
    assert_eq!(
        stale.error.details.unwrap().reason,
        ErrorReason::StaleRevision
    );
    observer.changes(|change| matches!(change, Change::ItemUpserted { item } if json!(item)["text"] == "edited externally")).await;
    let mut returning = Peer::connect(&runtime, Access::Observe).await;
    let refreshed = snapshot(returning.subscribe(json!({ "sessionId": session })).await);
    assert_ne!(refreshed.revision, previous_revision);
    assert!(matches!(
        send(&mut controller, &session, &refreshed.revision).await,
        Response::Success(_)
    ));
    controller.changes(|change| matches!(change, Change::TurnSet { turn, .. } if turn.status == TurnStatus::Completed)).await;
    assert_eq!(
        fs::read_to_string(&fixture.journal).unwrap(),
        "resume\nsend\nrelease\nresume\nsend\n"
    );

    fixture.edit_turns(Vec::clear);
    let reopened = returning
        .subscribe(json!({ "sessionId": session, "cursor": cursor }))
        .await;
    let retraction = controller
        .event(|change| matches!(change, Change::TimelineTrimmed { .. }))
        .await;
    assert_eq!(retraction.seq, reopened.seq);
    let empty = snapshot(reopened);
    assert!(empty.turn.is_none());
    assert!(empty.timeline.items.is_empty());
    let resumed_at_retraction = controller
        .subscribe(json!({ "sessionId": session, "cursor": retraction.cursor }))
        .await;
    assert!(matches!(
        resumed_at_retraction.view,
        SubscriptionView::Snapshot {
            reset_reason: Some(ResetReason::CursorExpired),
            snapshot,
        } if *snapshot == empty
    ));
    let Response::Error(blocked) = send(&mut controller, &session, &empty.revision).await else {
        panic!("a retracted history cannot authorize a send");
    };
    assert_eq!(
        blocked.error.details.unwrap().reason,
        ErrorReason::SessionBusy
    );
    assert_eq!(
        fs::read_to_string(&fixture.journal).unwrap(),
        "resume\nsend\nrelease\nresume\nsend\n"
    );
}

#[tokio::test]
async fn edit_to_latest_local_turn_before_first_refresh_rejects_stale_send() {
    let fixture = Fixture::new();
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let mut controller = Peer::connect(&runtime, Access::Control).await;
    let session = controller.list(8).await.sessions[0].session_id.clone();
    let initial = snapshot(controller.subscribe(json!({ "sessionId": session })).await);
    assert!(matches!(
        send(&mut controller, &session, &initial.revision).await,
        Response::Success(_)
    ));
    let completed = controller
        .changes(|change| matches!(change, Change::TurnSet { turn, .. } if turn.status == TurnStatus::Completed))
        .await;
    let previous_revision = completed
        .iter()
        .find_map(|change| match change {
            Change::TurnSet { revision, .. } => Some(revision),
            _ => None,
        })
        .unwrap();
    fixture.edit_turns(|turns| {
        let assistant = turns.last_mut().unwrap()["items"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|item| item["type"] == "agentMessage")
            .unwrap();
        assistant["text"] = json!("latest response edited externally");
    });
    let Response::Error(stale) = send(&mut controller, &session, previous_revision).await else {
        panic!("editing the latest turn must invalidate its revision before dispatch");
    };
    assert_eq!(
        stale.error.details.unwrap().reason,
        ErrorReason::StaleRevision
    );
    assert_eq!(
        fs::read_to_string(&fixture.journal).unwrap(),
        "resume\nsend\n"
    );
    let refreshed = snapshot(controller.subscribe(json!({ "sessionId": session })).await);
    assert_ne!(&refreshed.revision, previous_revision);
    assert!(refreshed.timeline.items.iter().any(|item| {
        matches!(item, TimelineItem::Assistant { text, .. } if text == "latest response edited externally")
    }));
    assert!(matches!(
        send(&mut controller, &session, &refreshed.revision).await,
        Response::Success(_)
    ));
    controller
        .changes(|change| matches!(change, Change::TurnSet { turn, .. } if turn.status == TurnStatus::Completed))
        .await;
    assert_eq!(
        fs::read_to_string(&fixture.journal).unwrap(),
        "resume\nsend\nrelease\nresume\nsend\n"
    );
}
