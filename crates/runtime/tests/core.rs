#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use omuvo_protocol::{
    Change, ErrorCode, ErrorReason, Interaction, Message, OperationStatus, ResetReason, Response,
    ResponseResult, SubscriptionView, TurnStatus, WorkbenchResult, decode_message,
};
use omuvo_runtime::{Access, Connection, Runtime};
use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("omuvo-core-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    async fn runtime(&self) -> Runtime {
        self.runtime_in(&self.0).await
    }

    async fn runtime_in(&self, workspace: &std::path::Path) -> Runtime {
        let executable = self.0.join("codex-fixture");
        let fixture = include_str!("fixtures/core-native.mjs")
            .replace(
                "__OMUVO_WORKSPACE__",
                &serde_json::to_string(&self.0).unwrap(),
            )
            .replace(
                "__OMUVO_TEST_JOURNAL__",
                &serde_json::to_string(&self.0.join("calls")).unwrap(),
            )
            .replace("__OMUVO_HISTORY__", "[]");
        fs::write(&executable, fixture).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match Runtime::open(&executable, workspace, &self.0.join("state")).await {
                    Ok(runtime) => return runtime,
                    Err(omuvo_runtime::StartupError::StateInUse) => {
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    Err(error) => panic!("failed to open Runtime fixture: {error}"),
                }
            }
        })
        .await
        .expect("fixture Runtime open deadline")
    }

    fn count(&self, method: &str) -> usize {
        fs::read_to_string(self.0.join("calls"))
            .unwrap()
            .lines()
            .filter(|line| *line == method)
            .count()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn call(
    connection: &mut Connection,
    events: &mut Receiver<Message>,
    id: &str,
    method: &str,
    params: Value,
    operation: Option<&str>,
) -> Response {
    let mut bytes =
        json!({ "kind": "request", "requestId": id, "method": method, "params": params });
    if let Some(operation) = operation {
        bytes["operationId"] = json!(operation);
    }
    let Message::Request(request) = decode_message(bytes.to_string().as_bytes()).unwrap() else {
        panic!("expected request")
    };
    assert!(connection.request(request).await);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await.expect("live connection") {
                Message::Response(Response::Success(response))
                    if response.request_id.as_str() == id =>
                {
                    return Response::Success(response);
                }
                Message::Response(Response::Error(response))
                    if response.request_id.as_str() == id =>
                {
                    return Response::Error(response);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("correlated response deadline")
}

async fn connected(
    runtime: &Runtime,
    principal: &str,
    access: Access,
) -> (Connection, Receiver<Message>) {
    let (mut connection, mut events) = runtime.connect(principal, access).unwrap();
    let reply = call(&mut connection, &mut events, "hello", "Protocol.hello", json!({
        "supportedVersions": ["1"],
        "requestedCapabilities": ["Operation.get", "Session.list", "Session.subscribe", "Session.create", "Turn.start", "Turn.stop", "Interaction.respond"],
    }), None).await;
    assert!(matches!(reply, Response::Success(_)));
    (connection, events)
}

#[tokio::test]
async fn model_override_requires_inspection_and_rechecks_the_native_catalog() {
    let sandbox = Sandbox::new();
    fs::write(sandbox.0.join("model-catalog"), []).unwrap();
    let runtime = sandbox.runtime().await;
    let (mut client, mut events) = runtime.connect("principal", Access::Control).unwrap();
    ok(call(&mut client, &mut events, "hello", "Protocol.hello", json!({
        "supportedVersions": ["1"],
        "requestedCapabilities": ["Agent.inspect", "Operation.get", "Session.list", "Session.subscribe", "Turn.start", "Turn.startImage"],
    }), None).await);
    assert_eq!(sandbox.count("model/list"), 0);
    let ResponseResult::SessionList(list) = ok(call(
        &mut client,
        &mut events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected session list")
    };
    let session = list.sessions[0].session_id.as_str();
    let ResponseResult::Subscribe(view) = ok(call(
        &mut client,
        &mut events,
        "sub",
        "Session.subscribe",
        json!({"sessionId":session}),
        None,
    )
    .await) else {
        panic!("expected subscription")
    };
    let SubscriptionView::Snapshot { snapshot, .. } = view.view else {
        panic!("expected snapshot")
    };
    let params = json!({
        "sessionId": session, "expectedRevision": snapshot.revision, "text": "test",
        "model": "fixture-model", "effort": "high"
    });
    let (mut legacy, mut legacy_events) = connected(&runtime, "legacy", Access::Control).await;
    assert!(matches!(call(
        &mut legacy, &mut legacy_events, "legacy-turn", "Turn.start", params.clone(), Some("legacy-op")
    ).await, Response::Error(error) if error.error.code == ErrorCode::UnsupportedMethod));
    assert!(matches!(call(
        &mut client, &mut events, "unchecked", "Turn.start", params.clone(), Some("unchecked-op")
    ).await, Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::AgentCapabilityUnavailable)));
    assert_eq!(sandbox.count("model/list"), 0);
    let ResponseResult::AgentInspect(catalog) = ok(call(
        &mut client,
        &mut events,
        "inspect",
        "Agent.inspect",
        json!({"profileId":"codex"}),
        None,
    )
    .await) else {
        panic!("expected inspection")
    };
    assert_eq!(catalog.models.len(), 1);
    assert_eq!(
        catalog.models[0]
            .efforts
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        ["low", "high"]
    );
    assert!(!catalog.models[0].image);
    assert_eq!(sandbox.count("thread/resume"), 0);
    assert_eq!(sandbox.count("model/list"), 1);
    fs::write(sandbox.0.join("stale-catalog"), []).unwrap();
    ok(call(
        &mut client,
        &mut events,
        "stale",
        "Turn.start",
        params.clone(),
        Some("stale-op"),
    )
    .await);
    let revision = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Event(event) = events.recv().await.unwrap()
                && let Some(revision) =
                    event
                        .data
                        .changes
                        .into_iter()
                        .find_map(|change| match change {
                            Change::TurnSet { turn, revision }
                                if turn.status == TurnStatus::Failed =>
                            {
                                Some(revision)
                            }
                            _ => None,
                        })
            {
                break revision;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(sandbox.count("model/list"), 2);
    assert_eq!(sandbox.count("turn/start"), 0);
    fs::remove_file(sandbox.0.join("stale-catalog")).unwrap();
    let mut params = params;
    params["expectedRevision"] = json!(revision);
    ok(call(
        &mut client,
        &mut events,
        "allowed",
        "Turn.start",
        params,
        Some("allowed-op"),
    )
    .await);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Event(event) = events.recv().await.unwrap()
                && event.data.changes.iter().any(|change| matches!(change, Change::TurnSet { turn, .. } if turn.status == TurnStatus::Completed))
            {
                break;
            }
        }
    }).await.unwrap();
    assert_eq!(sandbox.count("model/list"), 3);
    assert_eq!(sandbox.count("turn/start"), 1);
}

fn ok(reply: Response) -> ResponseResult {
    match reply {
        Response::Success(response) => response.result,
        Response::Error(error) => panic!("unexpected error {:?}", error.error),
    }
}

async fn workbench_peer(
    runtime: &Runtime,
    principal: &str,
    access: Access,
) -> (Connection, Receiver<Message>) {
    let (mut client, mut events) = runtime.connect(principal, access).unwrap();
    ok(call(
        &mut client,
        &mut events,
        "hello",
        "Protocol.hello",
        json!({
            "supportedVersions": ["1"],
            "requestedCapabilities": ["Workbench.read", "Workbench.save", "Session.list"],
        }),
        None,
    )
    .await);
    (client, events)
}

async fn read_workbench(
    client: &mut Connection,
    events: &mut Receiver<Message>,
) -> WorkbenchResult {
    let ResponseResult::Workbench(result) =
        ok(call(client, events, "read", "Workbench.read", json!({}), None).await)
    else {
        panic!("expected workbench state");
    };
    *result
}

fn settings(session_id: &str) -> Value {
    json!({
        "workspaces": [{"id":"personal","name":"Personal","projects":[]}],
        "assignments":[{"sessionId":session_id,"workspaceId":"personal"}],
        "layout":{
            "sidebarWidth":270,"readingWidth":800,"sidebarPosition":"left",
            "showReviews":false,"showLibrary":false,"showQuota":true,
            "order":"recent","showUnassigned":true,"showDates":true,"sendShortcut":"enter"
        },
        "positions":[{"sessionId":session_id,"itemId":"anchor","offset":10}],
        "lastSessionId":session_id,
        "drafts":[{"sessionId":session_id,"text":"fixture draft"}]
    })
}

#[tokio::test]
async fn workbench_persistence_checks_access_scope_and_cas_across_restarts() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut first, mut first_events) = workbench_peer(&runtime, "primary", Access::Control).await;
    let (mut second, mut second_events) =
        workbench_peer(&runtime, "primary", Access::Control).await;
    let (mut observer, mut observer_events) =
        workbench_peer(&runtime, "primary", Access::Observe).await;
    let (mut unrelated, mut unrelated_events) =
        workbench_peer(&runtime, "other", Access::Control).await;
    let initial = read_workbench(&mut first, &mut first_events).await;
    assert!(initial.state.is_none());
    assert_eq!(
        read_workbench(&mut second, &mut second_events)
            .await
            .revision,
        initial.revision
    );
    assert!(
        matches!(call(&mut observer, &mut observer_events, "blocked-read", "Workbench.read", json!({}), None).await,
        Response::Error(error) if error.error.code == ErrorCode::UnsupportedMethod)
    );
    assert!(
        matches!(call(&mut observer, &mut observer_events, "blocked-save", "Workbench.save", json!({"expectedRevision":initial.revision}), None).await,
        Response::Error(error) if error.error.code == ErrorCode::UnsupportedMethod)
    );
    assert!(
        matches!(call(&mut first, &mut first_events, "unknown", "Workbench.save",
        json!({"expectedRevision":initial.revision,"state":settings("outside")}), None).await,
        Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionMissing))
    );
    let ResponseResult::SessionList(list) = ok(call(
        &mut first,
        &mut first_events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected listed session")
    };
    let session = list.sessions[0].session_id.clone();
    let saved = settings(session.as_str());
    let ResponseResult::Workbench(saved_result) = ok(call(
        &mut first,
        &mut first_events,
        "save",
        "Workbench.save",
        json!({"expectedRevision":initial.revision,"state":saved}),
        None,
    )
    .await) else {
        panic!("expected saved workbench")
    };
    assert_ne!(saved_result.revision, initial.revision);
    assert_eq!(serde_json::to_value(&saved_result.state).unwrap(), saved);
    assert_eq!(
        read_workbench(&mut second, &mut second_events).await,
        *saved_result
    );
    assert!(
        read_workbench(&mut unrelated, &mut unrelated_events)
            .await
            .state
            .is_none()
    );
    assert!(
        matches!(call(&mut second, &mut second_events, "stale", "Workbench.save",
        json!({"expectedRevision":initial.revision}), None).await,
        Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::StaleRevision))
    );
    assert_eq!(sandbox.count("thread/read"), 0);
    assert_eq!(sandbox.count("thread/resume"), 0);

    drop((first, second, observer, unrelated, runtime));
    let other_root = sandbox.0.join("other-workspace");
    fs::create_dir(&other_root).unwrap();
    let runtime = sandbox.runtime_in(&other_root).await;
    let (mut isolated, mut isolated_events) =
        workbench_peer(&runtime, "primary", Access::Control).await;
    assert!(
        read_workbench(&mut isolated, &mut isolated_events)
            .await
            .state
            .is_none()
    );
    assert!(
        matches!(call(&mut isolated, &mut isolated_events, "foreign", "Workbench.save",
        json!({"expectedRevision":initial.revision,"state":saved}), None).await,
        Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionMissing))
    );

    drop((isolated, runtime));
    let runtime = sandbox.runtime().await;
    let (mut reopened, mut reopened_events) =
        workbench_peer(&runtime, "primary", Access::Control).await;
    assert_eq!(
        read_workbench(&mut reopened, &mut reopened_events).await,
        *saved_result
    );
    let mut updated = saved;
    updated["layout"]["sidebarWidth"] = json!(300);
    let ResponseResult::Workbench(updated) = ok(call(
        &mut reopened,
        &mut reopened_events,
        "save-layout",
        "Workbench.save",
        json!({"expectedRevision":saved_result.revision,"state":updated}),
        None,
    )
    .await) else {
        panic!("expected workbench update")
    };
    let ResponseResult::Workbench(cleared) = ok(call(
        &mut reopened,
        &mut reopened_events,
        "clear",
        "Workbench.save",
        json!({"expectedRevision":updated.revision}),
        None,
    )
    .await) else {
        panic!("expected clear confirmation")
    };
    assert_ne!(cleared.revision, updated.revision);
    assert!(cleared.state.is_none());
    assert!(
        matches!(call(&mut reopened, &mut reopened_events, "aba", "Workbench.save",
        json!({"expectedRevision":initial.revision}), None).await,
        Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::StaleRevision))
    );
    drop((reopened, runtime));
    let runtime = sandbox.runtime().await;
    let (mut reopened, mut reopened_events) =
        workbench_peer(&runtime, "primary", Access::Control).await;
    assert_eq!(
        read_workbench(&mut reopened, &mut reopened_events).await,
        *cleared
    );
}

#[tokio::test]
async fn session_create_rejects_an_unavailable_profile_before_native_dispatch() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let Response::Error(error) = call(
        &mut control,
        &mut events,
        "create",
        "Session.create",
        json!({ "profileId": "other-agent" }),
        Some("create-unavailable"),
    )
    .await
    else {
        panic!("expected an unavailable profile to be rejected")
    };
    assert_eq!(
        error.error.details.unwrap().reason,
        ErrorReason::AgentCapabilityUnavailable
    );
    assert_eq!(sandbox.count("thread/start"), 0);
}

#[tokio::test]
async fn preview_resume_stop_and_receipt_scope() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::SessionList(list) = ok(call(
        &mut control,
        &mut events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected session list")
    };
    let session = list.sessions[0].session_id.as_str();
    let ResponseResult::Subscribe(initial) = ok(call(
        &mut control,
        &mut events,
        "sub",
        "Session.subscribe",
        json!({ "sessionId": session }),
        None,
    )
    .await) else {
        panic!("expected subscription")
    };
    let SubscriptionView::Snapshot { snapshot, .. } = initial.view else {
        panic!("expected initial snapshot")
    };
    assert_eq!(sandbox.count("thread/resume"), 0);

    let (mut other, mut other_events) = connected(&runtime, "other", Access::Control).await;
    let rejected = call(
        &mut other,
        &mut other_events,
        "cursor",
        "Session.subscribe",
        json!({ "sessionId": session, "cursor": initial.cursor }),
        None,
    )
    .await;
    assert!(
        matches!(rejected, Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::InvalidCursor))
    );

    let (mut observer, mut observer_events) =
        connected(&runtime, "principal", Access::Observe).await;
    let params =
        json!({ "sessionId": session, "expectedRevision": snapshot.revision, "text": "test" });
    let rejected = call(
        &mut observer,
        &mut observer_events,
        "blocked",
        "Turn.start",
        params.clone(),
        Some("observer-op"),
    )
    .await;
    assert!(
        matches!(rejected, Response::Error(error) if error.error.code == ErrorCode::UnsupportedMethod)
    );

    let ResponseResult::Receipt(first) = ok(call(
        &mut control,
        &mut events,
        "start",
        "Turn.start",
        params.clone(),
        Some("start-op"),
    )
    .await) else {
        panic!("expected receipt")
    };
    let public_turn = first.details.unwrap().turn_id.unwrap();
    let duplicate = ok(call(
        &mut control,
        &mut events,
        "dup",
        "Turn.start",
        params.clone(),
        Some("start-op"),
    )
    .await);
    assert!(
        matches!(duplicate, ResponseResult::Receipt(receipt) if receipt.details.as_ref().is_some_and(|details| details.turn_id.as_ref() == Some(&public_turn)))
    );
    let contested = call(
        &mut control,
        &mut events,
        "competing",
        "Turn.start",
        params,
        Some("competing-op"),
    )
    .await;
    assert!(
        matches!(contested, Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionBusy))
    );
    let inaccessible = call(
        &mut other,
        &mut other_events,
        "query",
        "Operation.get",
        json!({ "operationId": "start-op" }),
        None,
    )
    .await;
    assert!(
        matches!(inaccessible, Response::Error(error) if error.error.code == ErrorCode::NotFound)
    );

    drop(control);
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::Subscribe(subscribed) = ok(call(
        &mut control,
        &mut events,
        "reconnect",
        "Session.subscribe",
        json!({ "sessionId": session, "cursor": initial.cursor }),
        None,
    )
    .await) else {
        panic!("expected resume")
    };
    assert!(matches!(subscribed.view, SubscriptionView::Resume {}));
    assert_eq!(subscribed.seq, initial.seq);
    let replayed = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(replayed, Message::Event(event) if event.seq.as_str() == "1" && event.subscription_id == subscribed.subscription_id)
    );

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = ok(call(&mut control, &mut events, "query-start", "Operation.get", json!({ "operationId": "start-op" }), None).await);
            if matches!(result, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Succeeded) { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("native start confirmation");

    let stale = call(
        &mut control,
        &mut events,
        "stale-stop",
        "Turn.stop",
        json!({ "sessionId": session, "turnId": "invalid" }),
        Some("stale-stop-op"),
    )
    .await;
    assert!(
        matches!(stale, Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::StaleTurn))
    );
    let stop = ok(call(
        &mut control,
        &mut events,
        "stop",
        "Turn.stop",
        json!({ "sessionId": session, "turnId": public_turn }),
        Some("stop-op"),
    )
    .await);
    assert!(
        matches!(stop, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Accepted)
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = ok(call(&mut control, &mut events, "query-stop", "Operation.get", json!({ "operationId": "stop-op" }), None).await);
            if matches!(result, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Succeeded) { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("native stop confirmation");
    assert_eq!(sandbox.count("thread/resume"), 1);
    assert_eq!(sandbox.count("turn/start"), 1);
    assert_eq!(sandbox.count("turn/interrupt"), 1);
}

#[tokio::test]
async fn competing_approval_dispatches_once_and_restart_preserves_turn_identity() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::SessionList(list) = ok(call(
        &mut control,
        &mut events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected list")
    };
    let session = &list.sessions[0].session_id;
    let ResponseResult::Subscribe(initial) = ok(call(
        &mut control,
        &mut events,
        "sub",
        "Session.subscribe",
        json!({ "sessionId": session }),
        None,
    )
    .await) else {
        panic!("expected snapshot")
    };
    let SubscriptionView::Snapshot { snapshot, .. } = initial.view else {
        panic!("expected snapshot")
    };
    let ResponseResult::Receipt(start) = ok(call(
        &mut control,
        &mut events,
        "start",
        "Turn.start",
        json!({
            "sessionId": session, "expectedRevision": snapshot.revision, "text": "approval",
        }),
        Some("approval-turn"),
    )
    .await) else {
        panic!("expected start receipt")
    };
    let turn = start.details.unwrap().turn_id.unwrap();
    let interaction = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Event(event) = events.recv().await.unwrap() {
                for change in event.data.changes {
                    if let Change::InteractionOpened {
                        interaction: Interaction::Approval { interaction_id, .. },
                    } = change
                    {
                        return interaction_id;
                    }
                }
            }
        }
    })
    .await
    .expect("approval opening");
    let (mut second, mut second_events) = connected(&runtime, "principal", Access::Control).await;
    let params = json!({ "sessionId": session, "turnId": turn, "interactionId": interaction, "response": { "kind": "approval", "decision": "acceptOnce" } });
    let incorrect = json!({ "sessionId": session, "turnId": turn, "interactionId": interaction, "response": { "kind": "approval", "decision": "cancel" } });
    let forbidden = call(
        &mut second,
        &mut second_events,
        "invalid",
        "Interaction.respond",
        incorrect,
        Some("invalid-answer"),
    )
    .await;
    assert!(
        matches!(forbidden, Response::Error(error) if error.error.code == ErrorCode::Forbidden)
    );
    let (first, second_reply) = tokio::join!(
        call(
            &mut control,
            &mut events,
            "approve-1",
            "Interaction.respond",
            params.clone(),
            Some("approve-first")
        ),
        call(
            &mut second,
            &mut second_events,
            "approve-2",
            "Interaction.respond",
            params,
            Some("approve-second")
        ),
    );
    let winning = match (first, second_reply) {
        (Response::Success(_), Response::Error(error)) => {
            assert_eq!(
                error.error.details.unwrap().reason,
                ErrorReason::InteractionClosed
            );
            "approve-first"
        }
        (Response::Error(error), Response::Success(_)) => {
            assert_eq!(
                error.error.details.unwrap().reason,
                ErrorReason::InteractionClosed
            );
            "approve-second"
        }
        pair => panic!("expected exactly one approval: {pair:?}"),
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = ok(call(&mut control, &mut events, "approval-result", "Operation.get", json!({ "operationId": winning }), None).await);
            if matches!(result, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Succeeded) { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("native approval confirmation");
    assert_eq!(sandbox.count("native/approval"), 1);
    drop(control);
    drop(second);
    drop(runtime);

    let runtime = sandbox.runtime().await;
    let (mut restarted, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::Subscribe(subscription) = ok(call(
        &mut restarted,
        &mut events,
        "recover",
        "Session.subscribe",
        json!({
            "sessionId": session, "cursor": initial.cursor,
        }),
        None,
    )
    .await) else {
        panic!("expected reconstructed subscription")
    };
    let SubscriptionView::Snapshot {
        snapshot,
        reset_reason: Some(ResetReason::EpochChanged),
    } = subscription.view
    else {
        panic!("expected epoch reset")
    };
    assert!(snapshot.turn.as_ref().is_some_and(|current| current.turn_id == turn && current.status == TurnStatus::Unknown));
    let blocked = call(&mut restarted, &mut events, "blocked-after-restart", "Turn.start", json!({
        "sessionId": session, "expectedRevision": snapshot.revision, "text": "should remain blocked",
    }), Some("unsafe-retry")).await;
    assert!(
        matches!(blocked, Response::Error(error) if error.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionBusy))
    );
    assert_eq!(sandbox.count("turn/start"), 1);
    assert_eq!(sandbox.count("native/approval"), 1);
}

#[tokio::test]
async fn stop_before_dispatch_withdraws_the_reserved_turn() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::SessionList(list) = ok(call(
        &mut control,
        &mut events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected list")
    };
    let session = &list.sessions[0].session_id;
    let ResponseResult::Subscribe(initial) = ok(call(
        &mut control,
        &mut events,
        "sub",
        "Session.subscribe",
        json!({ "sessionId": session }),
        None,
    )
    .await) else {
        panic!("expected snapshot")
    };
    let SubscriptionView::Snapshot { snapshot, .. } = initial.view else {
        panic!("expected snapshot projection")
    };
    let ResponseResult::Receipt(start) = ok(call(
        &mut control,
        &mut events,
        "start",
        "Turn.start",
        json!({
            "sessionId": session, "expectedRevision": snapshot.revision, "text": "withdraw me",
        }),
        Some("withdraw-start"),
    )
    .await) else {
        panic!("expected start receipt")
    };
    let turn = start.details.unwrap().turn_id.unwrap();
    let stopped = ok(call(
        &mut control,
        &mut events,
        "stop",
        "Turn.stop",
        json!({
            "sessionId": session, "turnId": turn,
        }),
        Some("withdraw-stop"),
    )
    .await);
    assert!(
        matches!(stopped, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Accepted)
    );
    let start = ok(call(
        &mut control,
        &mut events,
        "query-start",
        "Operation.get",
        json!({ "operationId": "withdraw-start" }),
        None,
    )
    .await);
    let stop = ok(call(
        &mut control,
        &mut events,
        "query-stop",
        "Operation.get",
        json!({ "operationId": "withdraw-stop" }),
        None,
    )
    .await);
    assert!(
        matches!(start, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Failed)
    );
    assert!(
        matches!(stop, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Succeeded)
    );
    tokio::task::yield_now().await;
    assert_eq!(sandbox.count("thread/resume"), 0);
    assert_eq!(sandbox.count("turn/start"), 0);
    assert_eq!(sandbox.count("turn/interrupt"), 0);
}

#[tokio::test]
async fn late_native_confirmation_settles_an_uncertain_turn_without_resending() {
    let sandbox = Sandbox::new();
    let runtime = sandbox.runtime().await;
    let (mut control, mut events) = connected(&runtime, "principal", Access::Control).await;
    let ResponseResult::SessionList(list) = ok(call(
        &mut control,
        &mut events,
        "list",
        "Session.list",
        json!({}),
        None,
    )
    .await) else {
        panic!("expected list")
    };
    let session = &list.sessions[0].session_id;
    let ResponseResult::Subscribe(initial) = ok(call(
        &mut control,
        &mut events,
        "sub",
        "Session.subscribe",
        json!({ "sessionId": session }),
        None,
    )
    .await) else {
        panic!("expected snapshot")
    };
    let SubscriptionView::Snapshot { snapshot, .. } = initial.view else {
        panic!("expected projection")
    };
    let started = ok(call(
        &mut control,
        &mut events,
        "start",
        "Turn.start",
        json!({
            "sessionId": session, "expectedRevision": snapshot.revision, "text": "late",
        }),
        Some("late-start"),
    )
    .await);
    let ResponseResult::Receipt(start) = started else {
        panic!("expected receipt")
    };
    let original_turn = start.details.unwrap().turn_id.unwrap();
    let statuses = tokio::time::timeout(Duration::from_secs(5), async {
        let mut statuses = Vec::new();
        loop {
            if let Message::Event(event) = events.recv().await.unwrap() {
                for change in event.data.changes {
                    if let Change::TurnSet { turn, .. } = change {
                        assert_eq!(turn.turn_id, original_turn);
                        statuses.push(turn.status);
                        if turn.status == TurnStatus::Completed {
                            return statuses;
                        }
                    }
                }
            }
        }
    })
    .await
    .expect("late authoritative confirmation");
    assert!(statuses.contains(&TurnStatus::Unknown));
    assert!(statuses.contains(&TurnStatus::Running));
    let receipt = ok(call(
        &mut control,
        &mut events,
        "settled",
        "Operation.get",
        json!({ "operationId": "late-start" }),
        None,
    )
    .await);
    assert!(
        matches!(receipt, ResponseResult::Receipt(receipt) if receipt.status == OperationStatus::Succeeded)
    );
    assert_eq!(sandbox.count("turn/start"), 1);
}
