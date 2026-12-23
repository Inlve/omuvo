#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use omuvo_protocol::{
    Capability, Change, Earlier, ErrorReason, Event, HelloResult, Id, MAX_HISTORY_PAGE_ITEMS,
    Message, ResetReason, Response, ResponseResult, SESSION_ACTIVITY_CAPABILITY, SessionActivity,
    SessionListResult, SessionSnapshot, SessionSubscribeResult, SubscriptionView, TimelineItem,
    TurnStatus, WorkbenchResult, decode_message,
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

    fn move_session(&self, path: &Path) {
        self.point_session(path, None);
    }

    fn point_session(&self, path: &Path, hold: Option<&str>) {
        let mut data: Value = serde_json::from_slice(&fs::read(&self.data).unwrap()).unwrap();
        data[1]["cwd"] = json!(path);
        if let Some(method) = hold {
            data[1]["fixtureHold"] = json!(method);
        } else {
            data[1].as_object_mut().unwrap().remove("fixtureHold");
        }
        fs::write(&self.data, data.to_string()).unwrap();
    }

    async fn wait_for_captured_history(&self) {
        timeout(Duration::from_secs(3), async {
            while !self.root.join("data.json.captured").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    fn release_captured_history(&self) {
        fs::write(self.root.join("data.json.release"), "").unwrap();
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
        Self::connect_with_activity(runtime, access, false).await.0
    }

    async fn connect_with_activity(
        runtime: &Runtime,
        access: Access,
        activity: bool,
    ) -> (Self, HelloResult) {
        let (connection, events) = runtime.connect("history", access).unwrap();
        let mut peer = Self { connection, events };
        let mut methods = vec![
            "Session.list",
            "Session.subscribe",
            "Session.history",
            "Operation.get",
            "Turn.start",
            "Workbench.read",
            "Workbench.save",
        ];
        if activity {
            methods.push(SESSION_ACTIVITY_CAPABILITY);
        }
        let ResponseResult::Hello(hello) = peer
            .call(
                "Protocol.hello",
                json!({ "supportedVersions": ["1"], "requestedCapabilities": methods }),
                false,
            )
            .await
        else {
            panic!("expected hello result");
        };
        (peer, hello)
    }

    async fn activity(&mut self) -> SessionActivity {
        timeout(Duration::from_secs(5), async {
            let Message::Activity(event) = self.events.recv().await.unwrap() else {
                panic!("expected background activity");
            };
            event.data
        })
        .await
        .unwrap()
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
                        let wire = serde_json::to_vec(&Message::Response(response)).unwrap();
                        let Message::Response(decoded) = decode_message(&wire).unwrap() else {
                            panic!("expected response");
                        };
                        return decoded;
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

    async fn workbench(&mut self) -> WorkbenchResult {
        let ResponseResult::Workbench(result) = self.call("Workbench.read", json!({}), false).await
        else {
            panic!("expected workbench state");
        };
        *result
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
async fn a_confirmed_workspace_move_withdraws_cached_activity_until_authorized_refresh() {
    for discover_move_in_list in [false, true] {
        let fixture = Fixture::new();
        let runtime = fixture.runtime(&fixture.inside, "state").await;
        let mut reader = Peer::connect(&runtime, Access::Observe).await;
        let session = reader.list(8).await.sessions.remove(0).session_id;
        reader.subscribe(json!({ "sessionId": session })).await;
        let (mut activity_peer, hello) =
            Peer::connect_with_activity(&runtime, Access::Observe, true).await;
        let initial = hello.activity.unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].session_id, session);
        assert_eq!(initial[0].status, Some(TurnStatus::Completed));

        fixture.move_session(&fixture.root.join("outside"));
        assert!(fixture.inside.is_dir());
        if discover_move_in_list {
            assert!(reader.list(8).await.sessions.is_empty());
        } else {
            let Response::Error(error) = reader
                .request("Session.subscribe", json!({ "sessionId": session }), false)
                .await
            else {
                panic!("moved session must be outside the read scope");
            };
            assert_eq!(
                error.error.details.unwrap().reason,
                ErrorReason::SessionMissing
            );
        }
        assert_eq!(
            activity_peer.activity().await,
            SessionActivity {
                session_id: session.clone(),
                turn_id: None,
                status: None,
                attention: None
            },
        );
        let (_, hello) = Peer::connect_with_activity(&runtime, Access::Observe, true).await;
        assert!(hello.activity.unwrap().is_empty());

        fixture.move_session(&fixture.inside);
        assert_eq!(reader.list(8).await.sessions[0].session_id, session);
        let (_, hello) = Peer::connect_with_activity(&runtime, Access::Observe, true).await;
        assert!(hello.activity.unwrap().is_empty());
        reader.subscribe(json!({ "sessionId": session })).await;
        assert_eq!(activity_peer.activity().await, initial[0]);
    }
}

#[tokio::test]
async fn late_history_observations_cannot_undo_fresher_activity_visibility() {
    for stale_listing in [false, true] {
        let fixture = Fixture::new();
        let runtime = fixture.runtime(&fixture.inside, "state").await;
        let mut reader = Peer::connect(&runtime, Access::Observe).await;
        let mut late_reader = Peer::connect(&runtime, Access::Observe).await;
        let session = reader.list(8).await.sessions.remove(0).session_id;
        reader.subscribe(json!({ "sessionId": session })).await;
        let (_, hello) = Peer::connect_with_activity(&runtime, Access::Observe, true).await;
        let initial = hello.activity.unwrap();
        let outside = fixture.root.join("outside");
        let (method, params) = if stale_listing {
            fixture.point_session(&outside, Some("thread/list"));
            ("Session.list", json!({ "limit": 8 }))
        } else {
            fixture.point_session(&fixture.inside, Some("thread/read"));
            ("Session.subscribe", json!({ "sessionId": session }))
        };
        let (late, ()) = tokio::join!(late_reader.request(method, params, false), async {
            fixture.wait_for_captured_history().await;
            if stale_listing {
                fixture.move_session(&fixture.inside);
                reader.subscribe(json!({ "sessionId": session })).await;
            } else {
                fixture.move_session(&outside);
                assert!(reader.list(8).await.sessions.is_empty());
            }
            fixture.release_captured_history();
        });
        let (_, hello) = Peer::connect_with_activity(&runtime, Access::Observe, true).await;
        if stale_listing {
            assert_eq!(hello.activity.unwrap(), initial);
        } else {
            assert!(matches!(late, Response::Error(_)));
            assert!(hello.activity.unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn concurrent_unchanged_history_reads_both_subscribe_when_the_earlier_read_finishes_last() {
    let fixture = Fixture::new();
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let mut first = Peer::connect(&runtime, Access::Observe).await;
    let mut second = Peer::connect(&runtime, Access::Observe).await;
    let session = first.list(8).await.sessions.remove(0).session_id;
    let initial = snapshot(first.subscribe(json!({ "sessionId": session })).await);

    fixture.point_session(&fixture.inside, Some("thread/read"));
    let (earlier, later) = tokio::join!(first.subscribe(json!({ "sessionId": session })), async {
        fixture.wait_for_captured_history().await;
        fixture.move_session(&fixture.inside);
        let subscription = second.subscribe(json!({ "sessionId": session })).await;
        fixture.release_captured_history();
        subscription
    });

    assert_ne!(earlier.subscription_id, later.subscription_id);
    assert_eq!(snapshot(earlier), initial);
    assert_eq!(snapshot(later), initial);
}

#[tokio::test]
async fn workbench_withdrawal_advances_revision_and_preserves_unrelated_state() {
    let fixture = Fixture::new();
    let mut records: Value = serde_json::from_slice(&fs::read(&fixture.data).unwrap()).unwrap();
    records[0]["cwd"] = json!(fixture.inside);
    fs::write(&fixture.data, records.to_string()).unwrap();
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let mut first = Peer::connect(&runtime, Access::Control).await;
    let mut second = Peer::connect(&runtime, Access::Control).await;
    let sessions = first.list(8).await.sessions;
    let session = &sessions
        .iter()
        .find(|entry| entry.title == "Inside")
        .unwrap()
        .session_id;
    let other = &sessions
        .iter()
        .find(|entry| entry.title == "Outside")
        .unwrap()
        .session_id;
    let initial = first.workbench().await;
    let state = json!({
        "workspaces": [{"id":"personal","name":"Personal","projects":[]}],
        "assignments": [{"sessionId":session,"workspaceId":"personal"}],
        "layout": {
            "sidebarWidth":270,"readingWidth":800,"sidebarPosition":"left",
            "showReviews":false,"showLibrary":false,"showQuota":true,
            "order":"recent","showUnassigned":true,"showDates":true,"sendShortcut":"enter"
        },
        "positions": [{"sessionId":session,"itemId":"anchor","offset":10}],
        "lastSessionId": session,
        "drafts": [
            {"sessionId":session,"text":"withdrawn draft"},
            {"sessionId":other,"text":"unrelated draft"}
        ]
    });
    let ResponseResult::Workbench(saved) = first
        .call(
            "Workbench.save",
            json!({"expectedRevision":initial.revision,"state":state}),
            false,
        )
        .await
    else {
        panic!("expected saved workbench state");
    };

    fixture.move_session(&fixture.root.join("unavailable"));
    assert_eq!(first.list(8).await.sessions.len(), 1);
    assert_eq!(first.workbench().await, *saved);

    fixture.point_session(&fixture.inside, Some("thread/list"));
    let (_, withdrawn) = tokio::join!(second.list(8), async {
        fixture.wait_for_captured_history().await;
        fixture.move_session(&fixture.root.join("outside"));
        let Response::Error(error) = first
            .request("Session.subscribe", json!({"sessionId":session}), false)
            .await
        else {
            panic!("expected session scope withdrawal");
        };
        assert_eq!(
            error.error.details.unwrap().reason,
            ErrorReason::SessionMissing
        );
        let withdrawn = first.workbench().await;
        fixture.release_captured_history();
        withdrawn
    });
    assert_ne!(withdrawn.revision, saved.revision);
    assert_eq!(second.workbench().await, withdrawn);
    let retained = withdrawn.state.as_ref().unwrap();
    assert!(retained.assignments.is_empty());
    assert!(retained.positions.is_empty());
    assert!(retained.last_session_id.is_none());
    let drafts = retained.drafts.as_ref().unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(&drafts[0].session_id, other);
    assert_eq!(drafts[0].text.as_str(), "unrelated draft");

    let Response::Error(error) = second
        .request(
            "Workbench.save",
            json!({"expectedRevision":saved.revision,"state":state}),
            false,
        )
        .await
    else {
        panic!("stale replacement cannot restore withdrawn data");
    };
    assert_eq!(
        error.error.details.unwrap().reason,
        ErrorReason::StaleRevision
    );
    drop((first, second, runtime));
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let mut reopened = Peer::connect(&runtime, Access::Control).await;
    assert_eq!(reopened.workbench().await, withdrawn);
    assert_eq!(reopened.list(8).await.sessions.len(), 1);
    let Response::Error(error) = reopened
        .request(
            "Workbench.save",
            json!({"expectedRevision":withdrawn.revision,"state":state}),
            false,
        )
        .await
    else {
        panic!("current replacement cannot restore out-of-scope references");
    };
    assert_eq!(
        error.error.details.unwrap().reason,
        ErrorReason::SessionMissing
    );
    let ResponseResult::Workbench(cleared) = reopened
        .call(
            "Workbench.save",
            json!({"expectedRevision":withdrawn.revision}),
            false,
        )
        .await
    else {
        panic!("expected clear confirmation");
    };
    assert!(cleared.state.is_none());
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
async fn history_pages_precede_the_anchor_without_mutating_the_session() {
    let fixture = Fixture::new();
    fixture.edit_turns(|turns| {
        turns.extend((1..56).map(|index| {
            json!({
                "id": format!("older-turn-{index}"),
                "status": "completed",
                "items": [{
                    "id": format!("older-item-{index}"),
                    "type": "agentMessage",
                    "text": format!("item {index}"),
                }],
            })
        }));
    });
    let runtime = fixture.runtime(&fixture.inside, "state").await;
    let (mut observer, hello) = Peer::connect_with_activity(&runtime, Access::Observe, true).await;
    assert!(hello.capabilities.contains(&Capability::SessionHistory));
    let session = observer.list(8).await.sessions.remove(0).session_id;
    let before = snapshot(observer.subscribe(json!({ "sessionId": session })).await);
    assert_eq!(before.timeline.items.len(), 16);
    let TimelineItem::Assistant {
        item_id: anchor, ..
    } = &before.timeline.items[0]
    else {
        panic!("expected assistant anchor");
    };
    let ResponseResult::History(page) = observer
        .call(
            "Session.history",
            json!({ "sessionId": session, "beforeItemId": anchor }),
            false,
        )
        .await
    else {
        panic!("expected history page");
    };
    assert_eq!(&page.before_item_id, anchor);
    assert_eq!(page.session_id, session);
    assert_eq!(page.timeline.earlier, Earlier::Omitted);
    assert_eq!(page.timeline.items.len(), MAX_HISTORY_PAGE_ITEMS);
    let TimelineItem::Assistant { item_id, text, .. } = &page.timeline.items[0] else {
        panic!("expected first assistant item");
    };
    assert_eq!(text, "item 8");
    assert!(matches!(
        page.timeline.items.last(),
        Some(TimelineItem::Assistant { text, .. }) if text == "item 39"
    ));
    let ResponseResult::History(oldest) = observer
        .call(
            "Session.history",
            json!({ "sessionId": session, "beforeItemId": item_id }),
            false,
        )
        .await
    else {
        panic!("expected a second page of history");
    };
    assert_eq!(oldest.timeline.items.len(), 8);
    assert_eq!(oldest.timeline.earlier, Earlier::Unknown);
    let TimelineItem::Assistant { item_id, text, .. } = &oldest.timeline.items[0] else {
        panic!("expected first assistant item");
    };
    assert_eq!(text, "initial content");
    let ResponseResult::History(empty) = observer
        .call(
            "Session.history",
            json!({ "sessionId": session, "beforeItemId": item_id }),
            false,
        )
        .await
    else {
        panic!("expected end of visible history");
    };
    assert!(empty.timeline.items.is_empty());
    assert_eq!(empty.timeline.earlier, Earlier::Unknown);
    let Response::Error(stale) = observer
        .request(
            "Session.history",
            json!({ "sessionId": session, "beforeItemId": "not-an-item" }),
            false,
        )
        .await
    else {
        panic!("anchor must belong to the session");
    };
    assert_eq!(
        stale.error.details.unwrap().reason,
        ErrorReason::StaleRevision
    );
    let after = snapshot(observer.subscribe(json!({ "sessionId": session })).await);
    assert_eq!(before, after);
    assert!(
        !fixture.journal.exists(),
        "history must not resume, send, or release"
    );

    fixture.move_session(&fixture.root.join("outside"));
    let Response::Error(hidden) = observer
        .request(
            "Session.history",
            json!({ "sessionId": session, "beforeItemId": anchor }),
            false,
        )
        .await
    else {
        panic!("out-of-scope history must stay private");
    };
    assert_eq!(
        hidden.error.details.unwrap().reason,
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
