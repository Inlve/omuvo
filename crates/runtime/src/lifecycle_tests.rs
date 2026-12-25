use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    time::{Duration, Instant},
};

use omuvo_agent_core::{
    Event, InteractionHandle, InteractionResolution, ItemKey, NativeItem, TimelineUpdate,
    TurnIdentity,
};
use omuvo_protocol::{
    ActivityAttention, ApprovalDecision, Change, ClosureOutcome, ErrorReason, Interaction, Message,
    Method, OperationDetails, OperationStatus, Question, SessionSummary, TextStatus, TimelineItem,
    Turn, TurnStatus,
};
use serde_json::json;

use crate::{
    Access, Core, Id, Runtime, Workspace, new_id,
    state::{ActiveTurn, Operation, Session, State},
    store::Store,
};

struct Fixture {
    runtime: Runtime,
    directory: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("omuvo-lifecycle-{}", new_id().as_str()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .unwrap();
        let workspace = Workspace::pin(&directory).unwrap();
        let state = State::new(Store::open(&directory).unwrap(), workspace.clone()).unwrap();
        let runtime = Runtime(std::sync::Arc::new(Core {
            state: std::sync::Mutex::new(state),
            agents: Vec::new(),
            workspace,
            history_reads: tokio::sync::Semaphore::new(2),
        }));
        Self { runtime, directory }
    }

    fn session(&self, profile: &Id) -> Id {
        let id = new_id();
        let summary = SessionSummary {
            session_id: id.clone(),
            profile_id: profile.clone(),
            agent_kind: "fixture".into(),
            title: "Fixture".into(),
            archived: false,
            created_at: None,
            updated_at: None,
            workspace_id: None,
            workspace_label: None,
            configured_model: None,
        };
        self.runtime.state().sessions.insert(
            id.clone(),
            Session::new(
                "shared-native-session".into(),
                summary,
                Some(self.runtime.0.workspace.clone()),
            ),
        );
        id
    }

    fn reserve(&self, session: &Id, dispatched: bool, stop: bool) -> (Id, Id, Option<Id>) {
        let turn = new_id();
        let start_id = new_id();
        let stop_id = stop.then(new_id);
        let mut state = self.runtime.state();
        state.store.reserve_turn(session, &turn).unwrap();
        let create_operation = |id: &Id, status| {
            let mut receipt = state
                .store
                .accept(
                    "test",
                    id.clone(),
                    b"fixture",
                    OperationDetails {
                        session_id: session.clone(),
                        turn_id: Some(turn.clone()),
                        interaction_id: None,
                    },
                )
                .unwrap();
            receipt.status = status;
            state.store.update("test", &receipt).unwrap();
            Operation {
                principal: "test".into(),
                receipt,
            }
        };
        let start = create_operation(
            &start_id,
            if dispatched {
                OperationStatus::InProgress
            } else {
                OperationStatus::Accepted
            },
        );
        let stop = stop_id
            .as_ref()
            .map(|id| create_operation(id, OperationStatus::Accepted));
        let session = state.sessions.get_mut(session).unwrap();
        session.set_turn(Turn {
            turn_id: turn.clone(),
            status: TurnStatus::Starting,
            failure_code: None,
            reported_model: None,
        });
        session.active = Some(ActiveTurn {
            supersedes: None,
            id: turn.clone(),
            native: None,
            start,
            stop,
            dispatched,
            interrupt_target: None,
        });
        (turn, start_id, stop_id)
    }

    fn receipt(&self, operation: &Id) -> OperationStatus {
        self.runtime
            .state()
            .store
            .get("test", operation)
            .unwrap()
            .unwrap()
            .receipt
            .status
    }

    fn status(&self, session: &Id) -> TurnStatus {
        self.runtime.state().sessions[session]
            .snapshot
            .turn
            .as_ref()
            .unwrap()
            .status
    }

    fn bound(&self, session: &Id) -> Option<String> {
        self.runtime.state().sessions[session]
            .active
            .as_ref()
            .and_then(|turn| turn.native.clone())
    }

    async fn send(&self, profile: &Id, event: Event) {
        self.runtime.native_event(profile, event, None).await;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn identity(native: &str, hint: Option<Id>) -> TurnIdentity {
    TurnIdentity {
        native_id: native.into(),
        public_hint: hint,
    }
}

fn started(turn: TurnIdentity) -> Event {
    Event::Started {
        session_id: "shared-native-session".into(),
        turn,
        user: None,
    }
}

fn finished(turn: TurnIdentity, status: TurnStatus) -> Event {
    Event::Finished {
        session_id: "shared-native-session".into(),
        turn,
        status,
    }
}

#[tokio::test]
async fn reported_models_follow_the_current_native_turn_without_changing_write_revision() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (first, _, _) = fixture.reserve(&session, true, false);
    let first = identity("first-native", Some(first));
    let report = |turn, model| Event::ModelReported {
        session_id: "shared-native-session".into(),
        turn,
        model: Id::new(model).unwrap(),
    };
    let snapshot = || fixture.runtime.state().sessions[&session].snapshot.clone();
    fixture
        .send(
            &profile,
            report(first.clone(), "before-native-confirmation"),
        )
        .await;
    assert!(snapshot().turn.unwrap().reported_model.is_none());
    fixture.send(&profile, started(first.clone())).await;
    let revision = snapshot().revision;
    fixture
        .send(&profile, report(first.clone(), "provider/model:small"))
        .await;
    assert_eq!(snapshot().revision, revision);
    assert_eq!(
        snapshot().turn.unwrap().reported_model.unwrap().as_str(),
        "provider/model:small"
    );
    fixture
        .send(&profile, report(first.clone(), "https://unexpected"))
        .await;
    fixture
        .send(&profile, finished(first.clone(), TurnStatus::Completed))
        .await;
    assert_eq!(
        snapshot().turn.unwrap().reported_model.unwrap().as_str(),
        "provider/model:small"
    );
    let (second, _, _) = fixture.reserve(&session, true, false);
    let second = identity("second-native", Some(second));
    fixture.send(&profile, started(second.clone())).await;
    let revision = snapshot().revision;
    fixture
        .send(&profile, report(first, "late-first-model"))
        .await;
    fixture
        .send(&new_id(), report(second.clone(), "wrong-profile-model"))
        .await;
    assert!(snapshot().turn.unwrap().reported_model.is_none());
    assert_eq!(snapshot().revision, revision);
    fixture
        .send(
            &profile,
            Event::FinishedWithTimeline {
                session_id: "shared-native-session".into(),
                turn: second,
                status: TurnStatus::Completed,
                updates: vec![TimelineUpdate::Model(Id::new("final-model").unwrap())],
            },
        )
        .await;
    assert_eq!(
        snapshot().turn.unwrap().reported_model.unwrap().as_str(),
        "final-model"
    );
}

#[tokio::test]
async fn session_activity_reports_attention_precedence_and_failure_without_a_subscription() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (turn, _, _) = fixture.reserve(&session, true, false);
    let identity = identity("native-activity", Some(turn.clone()));
    let (peer, mut events) = fixture
        .runtime
        .connect("observer", Access::Observe)
        .unwrap();
    fixture
        .runtime
        .state()
        .peers
        .get_mut(&peer.id)
        .unwrap()
        .activity = Some(Default::default());

    let mut verify = |status, attention| {
        let Message::Activity(event) = events.try_recv().unwrap() else {
            panic!("expected only activity, even without a full subscription");
        };
        assert_eq!(event.data.session_id, session);
        assert_eq!(event.data.turn_id.as_ref(), Some(&turn));
        assert_eq!(event.data.status, Some(status));
        assert_eq!(event.data.attention, attention);
    };

    fixture.send(&profile, started(identity.clone())).await;
    verify(TurnStatus::Running, None);
    let approval_handle = InteractionHandle::new("fixture-approval".into());
    for (handle, interaction, attention) in [
        (
            InteractionHandle::new("fixture-input".into()),
            Interaction::Input {
                interaction_id: new_id(),
                turn_id: turn.clone(),
                title: "private input".into(),
                reason: None,
                expires_at: None,
                questions: vec![Question::FreeText {
                    question_id: new_id(),
                    prompt: "private prompt".into(),
                }],
            },
            ActivityAttention::Input,
        ),
        (
            approval_handle.clone(),
            Interaction::Approval {
                interaction_id: new_id(),
                turn_id: turn.clone(),
                title: "private approval".into(),
                reason: None,
                expires_at: None,
                allowed_decisions: vec![ApprovalDecision::AcceptOnce],
            },
            ActivityAttention::Approval,
        ),
    ] {
        fixture
            .send(
                &profile,
                Event::InteractionRequested {
                    session_id: "shared-native-session".into(),
                    turn: identity.clone(),
                    handle,
                    projection: interaction,
                },
            )
            .await;
        verify(TurnStatus::Running, Some(attention));
    }
    fixture
        .send(
            &profile,
            Event::InteractionResolved {
                session_id: "shared-native-session".into(),
                handle: approval_handle,
                resolution: InteractionResolution::Responded,
            },
        )
        .await;
    verify(TurnStatus::Running, Some(ActivityAttention::Input));
    fixture
        .send(&profile, finished(identity, TurnStatus::Failed))
        .await;
    verify(TurnStatus::Failed, None);
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn late_start_and_completion_cannot_rebind_another_reservation() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let other_profile = new_id();
    let other = fixture.session(&other_profile);
    let (previous, _, _) = fixture.reserve(&session, true, false);
    fixture
        .send(
            &profile,
            started(identity("previous", Some(previous.clone()))),
        )
        .await;
    fixture
        .send(
            &profile,
            finished(identity("previous", None), TurnStatus::Completed),
        )
        .await;
    assert_eq!(fixture.status(&session), TurnStatus::Completed);

    let (current, operation, _) = fixture.reserve(&session, true, false);
    fixture.reserve(&other, true, false);
    fixture
        .send(&profile, started(identity("previous", None)))
        .await;
    fixture
        .send(
            &profile,
            started(identity("unseen", Some(previous.clone()))),
        )
        .await;
    fixture
        .send(
            &profile,
            finished(identity("previous", Some(previous)), TurnStatus::Failed),
        )
        .await;
    assert_eq!(fixture.bound(&session), None);
    assert_eq!(fixture.receipt(&operation), OperationStatus::InProgress);

    fixture
        .send(&profile, started(identity("current", Some(current))))
        .await;
    fixture
        .send(
            &profile,
            finished(identity("previous", None), TurnStatus::Stopped),
        )
        .await;
    assert_eq!(fixture.bound(&session).as_deref(), Some("current"));
    assert_eq!(fixture.status(&session), TurnStatus::Running);
    assert_eq!(fixture.status(&other), TurnStatus::Starting);
}

#[tokio::test]
async fn correlated_start_with_unbindable_native_id_keeps_the_write_reservation() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (prior, _, _) = fixture.reserve(&session, true, false);
    fixture
        .send(
            &profile,
            started(identity("already-bound", Some(prior.clone()))),
        )
        .await;
    fixture
        .send(
            &profile,
            finished(
                identity("already-bound", Some(prior.clone())),
                TurnStatus::Completed,
            ),
        )
        .await;
    let (current, operation, _) = fixture.reserve(&session, true, false);

    fixture
        .send(
            &profile,
            started(identity("already-bound", Some(current.clone()))),
        )
        .await;
    assert_eq!(fixture.status(&session), TurnStatus::Unknown);
    assert_eq!(fixture.receipt(&operation), OperationStatus::OutcomeUnknown);
    {
        let state = fixture.runtime.state();
        let active = state.store.active_turn(&session).unwrap().unwrap();
        assert_eq!(active.0, current.as_str());
        assert!(active.1.is_none());
        assert_eq!(
            state.store.turn_id(&session, "already-bound").unwrap(),
            Some(prior)
        );
    }

    fixture
        .send(
            &profile,
            started(identity("new-native-turn", Some(current))),
        )
        .await;
    assert_eq!(fixture.status(&session), TurnStatus::Running);
    assert_eq!(fixture.receipt(&operation), OperationStatus::Succeeded);
}

#[tokio::test]
async fn unknown_terminal_event_without_release_preserves_late_completion() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (current, operation, _) = fixture.reserve(&session, true, false);
    let turn = identity("active-native-turn", Some(current.clone()));
    fixture.send(&profile, started(turn.clone())).await;
    fixture
        .send(&profile, finished(turn.clone(), TurnStatus::Unknown))
        .await;

    assert_eq!(fixture.status(&session), TurnStatus::Unknown);
    assert_eq!(fixture.receipt(&operation), OperationStatus::Succeeded);
    {
        let state = fixture.runtime.state();
        assert!(!state.sessions[&session].can_recover());
        let reserved = state.store.active_turn(&session).unwrap().unwrap();
        assert_eq!(reserved.0, current.as_str());
        assert_eq!(reserved.1.as_deref(), Some("active-native-turn"));
    }

    fixture
        .send(&profile, finished(turn, TurnStatus::Completed))
        .await;
    assert_eq!(fixture.status(&session), TurnStatus::Completed);
    assert!(
        fixture
            .runtime
            .state()
            .store
            .active_turn(&session)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn terminal_evidence_can_win_before_start_or_stop_confirmation() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (turn, start_op, stop_op) = fixture.reserve(&session, true, true);
    let (connection, mut events) = fixture.runtime.connect("test", Access::Control).unwrap();
    fixture
        .runtime
        .state()
        .subscribe(&connection.id, new_id(), &session, None)
        .unwrap();
    assert!(matches!(events.try_recv().unwrap(), Message::Response(_)));

    let terminal = identity(turn.as_str(), Some(turn.clone()));
    fixture
        .send(&profile, finished(terminal.clone(), TurnStatus::Completed))
        .await;
    let Message::Event(event) = events.try_recv().unwrap() else {
        panic!("expected terminal change");
    };
    assert!(matches!(event.data.changes.as_slice(), [
        Change::TurnSet { turn, .. },
    ] if turn.status == TurnStatus::Completed));
    fixture.send(&profile, started(terminal)).await;
    assert!(events.try_recv().is_err());
    assert_eq!(fixture.status(&session), TurnStatus::Completed);
    assert_eq!(fixture.receipt(&start_op), OperationStatus::Succeeded);
    assert_eq!(fixture.receipt(&stop_op.unwrap()), OperationStatus::Failed);
    let state = fixture.runtime.state();
    assert!(state.store.active_turn(&session).unwrap().is_none());
    assert_eq!(
        state
            .store
            .observed_turn_status(&session, turn.as_str())
            .unwrap(),
        Some(TurnStatus::Completed)
    );
}

#[tokio::test]
async fn early_timeline_is_applied_in_order_before_the_terminal_change() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (turn, start_op, stop_op) = fixture.reserve(&session, true, true);
    let (connection, mut events) = fixture.runtime.connect("test", Access::Control).unwrap();
    fixture
        .runtime
        .state()
        .subscribe(&connection.id, new_id(), &session, None)
        .unwrap();
    assert!(matches!(events.try_recv().unwrap(), Message::Response(_)));

    let key = ItemKey {
        domain: "item",
        value: "native-assistant".into(),
    };
    let updates = || {
        vec![
            TimelineUpdate::Item(NativeItem {
                key: key.clone(),
                projection: TimelineItem::Assistant {
                    item_id: new_id(),
                    turn_id: new_id(),
                    status: TextStatus::Streaming,
                    text: "first".into(),
                    truncated: false,
                },
            }),
            TimelineUpdate::Text {
                item: key.clone(),
                text: " second".into(),
            },
        ]
    };
    fixture
        .send(
            &profile,
            Event::FinishedWithTimeline {
                session_id: "shared-native-session".into(),
                turn: identity("native-turn", Some(new_id())),
                status: TurnStatus::Completed,
                updates: updates(),
            },
        )
        .await;
    assert!(events.try_recv().is_err());
    assert_eq!(fixture.status(&session), TurnStatus::Starting);

    fixture
        .send(
            &profile,
            Event::FinishedWithTimeline {
                session_id: "shared-native-session".into(),
                turn: identity("native-turn", Some(turn.clone())),
                status: TurnStatus::Completed,
                updates: updates(),
            },
        )
        .await;
    let Message::Event(item) = events.try_recv().unwrap() else {
        panic!("expected item");
    };
    let [
        Change::ItemUpserted {
            item:
                TimelineItem::Assistant {
                    turn_id,
                    item_id,
                    text,
                    ..
                },
        },
    ] = item.data.changes.as_slice()
    else {
        panic!("expected assistant item");
    };
    assert_eq!(turn_id, &turn);
    assert_eq!(text, "first");
    let Message::Event(delta) = events.try_recv().unwrap() else {
        panic!("expected delta");
    };
    assert!(
        matches!(delta.data.changes.as_slice(), [Change::ItemTextAppended {
        item_id: appended_id, text, ..
    }] if appended_id == item_id && text == " second")
    );
    let Message::Event(terminal) = events.try_recv().unwrap() else {
        panic!("expected terminal event");
    };
    assert!(matches!(terminal.data.changes.as_slice(), [
        Change::TurnSet { turn, .. },
        Change::ItemUpserted { item: TimelineItem::Assistant { text, status: TextStatus::Completed, .. } },
    ] if turn.status == TurnStatus::Completed && text == "first second"));
    assert!(events.try_recv().is_err());
    assert_eq!(fixture.receipt(&start_op), OperationStatus::Succeeded);
    assert_eq!(fixture.receipt(&stop_op.unwrap()), OperationStatus::Failed);
}

#[tokio::test]
async fn reopened_history_applies_observed_terminal_outcomes_to_partial_replies() {
    let fixture = Fixture::new();
    let state_path = fixture.directory.join("restart-state");
    let executable = fixture.directory.join("history-fixture");
    let history_turn = |turn: &str, text: &str| {
        json!({
            "id": turn,
            "items": [{ "id": format!("{turn}-reply"), "type": "agentMessage", "status": "unknown", "text": text }],
        })
    };
    let history = json!([
        history_turn("native-stopped", "Stopped partial reply"),
        history_turn("native-unobserved", "Unverified reply"),
        history_turn("native-failed", "Failed partial reply"),
        { "id": "native-completed", "status": "completed", "items": [{ "id": "native-completed-reply", "type": "agentMessage", "text": "Complete native reply" }] },
    ]);
    let fixture_script = include_str!("../tests/fixtures/core-native.mjs")
        .replace(
            "__OMUVO_WORKSPACE__",
            &serde_json::to_string(&fixture.directory).unwrap(),
        )
        .replace(
            "__OMUVO_TEST_JOURNAL__",
            &serde_json::to_string(&fixture.directory.join("calls")).unwrap(),
        )
        .replace("__OMUVO_HISTORY__", &history.to_string());
    fs::write(&executable, fixture_script).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let stopped = new_id();
    let failed = new_id();
    let completed = new_id();
    let session = {
        let store = Store::open(&state_path).unwrap();
        let profile = omuvo_codex_adapter::default_profile().id;
        let session = store.session(&profile, "native-existing", None).unwrap();
        for (native, turn, status) in [
            ("native-stopped", &stopped, TurnStatus::Stopped),
            ("native-failed", &failed, TurnStatus::Failed),
            ("native-completed", &completed, TurnStatus::Stopped),
        ] {
            store.reserve_turn(&session, turn).unwrap();
            store.bind_turn(&session, turn, native).unwrap();
            store
                .finalize_observed_turn(&session, turn, native, status)
                .unwrap();
        }
        session
    };
    let runtime = Runtime::open(&executable, &fixture.directory, &state_path)
        .await
        .unwrap();
    runtime.load(&session).await.unwrap();
    let state = runtime.state();
    let snapshot = &state.sessions[&session].snapshot;
    assert!(
        matches!(snapshot.turn.as_ref(), Some(turn) if turn.turn_id == completed && turn.status == TurnStatus::Completed)
    );
    let replies = snapshot
        .timeline
        .items
        .iter()
        .map(|item| {
            let TimelineItem::Assistant {
                turn_id,
                text,
                status,
                ..
            } = item
            else {
                panic!("expected assistant history item");
            };
            (turn_id, text.as_str(), *status)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        replies[0],
        (&stopped, "Stopped partial reply", TextStatus::Cancelled)
    );
    assert_eq!(
        (replies[1].1, replies[1].2),
        ("Unverified reply", TextStatus::Unknown)
    );
    assert_eq!(
        replies[2],
        (&failed, "Failed partial reply", TextStatus::Failed)
    );
    assert_eq!(
        replies[3],
        (&completed, "Complete native reply", TextStatus::Completed)
    );
}

#[tokio::test]
async fn native_interaction_evidence_settles_the_matching_receipt() {
    for (resolution, status, outcome) in [
        (
            InteractionResolution::Responded,
            OperationStatus::Succeeded,
            ClosureOutcome::Responded,
        ),
        (
            InteractionResolution::Withdrawn,
            OperationStatus::Failed,
            ClosureOutcome::Withdrawn,
        ),
        (
            InteractionResolution::Unknown,
            OperationStatus::OutcomeUnknown,
            ClosureOutcome::Unknown,
        ),
    ] {
        let fixture = Fixture::new();
        let profile = new_id();
        let session = fixture.session(&profile);
        let (turn, _, _) = fixture.reserve(&session, true, false);
        let native_turn = identity("current", Some(turn.clone()));
        fixture.send(&profile, started(native_turn.clone())).await;
        let handle = InteractionHandle::new("fixture-approval".into());
        fixture
            .send(
                &profile,
                Event::InteractionRequested {
                    session_id: "shared-native-session".into(),
                    turn: native_turn,
                    handle: handle.clone(),
                    projection: Interaction::Approval {
                        interaction_id: new_id(),
                        turn_id: turn.clone(),
                        title: "Read workspace file".into(),
                        reason: None,
                        expires_at: None,
                        allowed_decisions: vec![ApprovalDecision::AcceptOnce],
                    },
                },
            )
            .await;
        let operation_id = new_id();
        let interaction_id = {
            let mut state = fixture.runtime.state();
            let interaction_id = state.sessions[&session]
                .interactions
                .keys()
                .next()
                .unwrap()
                .clone();
            let mut receipt = state
                .store
                .accept(
                    "test",
                    operation_id.clone(),
                    b"approval",
                    OperationDetails {
                        session_id: session.clone(),
                        turn_id: Some(turn),
                        interaction_id: Some(interaction_id.clone()),
                    },
                )
                .unwrap();
            receipt.status = OperationStatus::InProgress;
            state.store.update("test", &receipt).unwrap();
            state
                .sessions
                .get_mut(&session)
                .unwrap()
                .interactions
                .get_mut(&interaction_id)
                .unwrap()
                .dispatching = Some(Operation {
                principal: "test".into(),
                receipt,
            });
            interaction_id
        };
        let (connection, mut events) = fixture.runtime.connect("test", Access::Control).unwrap();
        {
            let mut state = fixture.runtime.state();
            state.peers.get_mut(&connection.id).unwrap().methods = Some(vec![Method::OperationGet]);
            state
                .subscribe(&connection.id, new_id(), &session, None)
                .unwrap();
        }
        assert!(matches!(events.try_recv().unwrap(), Message::Response(_)));
        fixture
            .send(
                &profile,
                Event::InteractionResolved {
                    session_id: "shared-native-session".into(),
                    handle,
                    resolution,
                },
            )
            .await;
        let Message::Event(event) = events.try_recv().unwrap() else {
            panic!("expected interaction closure");
        };
        assert!(matches!(
            event.data.changes.as_slice(),
            [Change::InteractionClosed {
                interaction_id: closed,
                outcome: actual,
                operation_id: Some(operation),
            }] if closed == &interaction_id && *actual == outcome && operation == &operation_id
        ));
        let state = fixture.runtime.state();
        assert!(state.sessions[&session].snapshot.interactions.is_empty());
        let receipt = state
            .store
            .get("test", &operation_id)
            .unwrap()
            .unwrap()
            .receipt;
        assert_eq!(receipt.status, status);
        assert_eq!(
            receipt
                .error
                .and_then(|error| error.details)
                .map(|details| details.reason),
            (resolution == InteractionResolution::Withdrawn)
                .then_some(ErrorReason::InteractionClosed),
        );
    }
}

#[tokio::test]
async fn release_notification_never_settles_a_newer_resource_probe() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let old = new_id();
    let current = new_id();
    {
        let mut state = fixture.runtime.state();
        let session = state.sessions.get_mut(&session).unwrap();
        session.loaded = true;
        session.lease_releasing = true;
        session.lease_release_id = Some(current.clone());
    }
    fixture
        .send(
            &profile,
            Event::Released {
                session_id: "shared-native-session".into(),
            },
        )
        .await;
    fixture.runtime.apply_release_outcome(&session, &old, true);
    assert!(fixture.runtime.state().sessions[&session].loaded);
    fixture
        .runtime
        .apply_release_outcome(&session, &current, true);
    assert!(!fixture.runtime.state().sessions[&session].loaded);
}

#[tokio::test]
async fn late_release_after_probe_budget_reopens_confirmation() {
    let fixture = Fixture::new();
    let profile = new_id();
    let id = fixture.session(&profile);
    let release = new_id();
    {
        let mut state = fixture.runtime.state();
        let session = state.sessions.get_mut(&id).unwrap();
        session.loaded = true;
        session.lease_releasing = true;
        session.lease_release_id = Some(release.clone());
        session.lease_checks = 6;
        session.last_write = Some(Instant::now() - Duration::from_secs(3));
    }
    fixture.runtime.reap_leases();
    assert!(!fixture.runtime.state().sessions[&id].lease_checking);

    fixture
        .send(
            &profile,
            Event::Released {
                session_id: "shared-native-session".into(),
            },
        )
        .await;
    assert!(fixture.runtime.state().sessions[&id].lease_releasing);
    fixture.runtime.reap_leases();
    assert!(fixture.runtime.state().sessions[&id].lease_checking);
    fixture.runtime.apply_release_outcome(&id, &release, true);
    assert!(!fixture.runtime.state().sessions[&id].loaded);
}

#[tokio::test]
async fn fresh_expiry_cannot_race_a_new_subscription() {
    let fixture = Fixture::new();
    let profile = new_id();
    let id = fixture.session(&profile);
    let (peer, _events) = fixture.runtime.connect("test", Access::Control).unwrap();
    {
        let mut state = fixture.runtime.state();
        let session = state.sessions.get_mut(&id).unwrap();
        session.loaded = true;
        session.fresh = true;
        session.last_write = Some(Instant::now() - Duration::from_secs(61));
        state.subscribe(&peer.id, new_id(), &id, None).unwrap();
    }
    fixture.runtime.reap_leases();
    assert!(!fixture.runtime.state().sessions[&id].lease_releasing);
    drop(peer);

    fixture.runtime.reap_leases();
    let (peer, _events) = fixture.runtime.connect("test", Access::Control).unwrap();
    let release = {
        let mut state = fixture.runtime.state();
        assert_eq!(
            state
                .subscribe(&peer.id, new_id(), &id, None)
                .unwrap_err()
                .details
                .unwrap()
                .reason,
            ErrorReason::SessionBusy
        );
        state.sessions[&id].lease_release_id.clone().unwrap()
    };
    fixture.runtime.apply_release_outcome(&id, &release, false);
    assert!(fixture.runtime.state().sessions[&id].fresh);
    fixture.runtime.apply_release_outcome(&id, &release, true);
    assert!(!fixture.runtime.state().sessions.contains_key(&id));
}

#[tokio::test]
async fn idle_leases_expire_and_evict_in_least_recently_used_order() {
    let fixture = Fixture::new();
    let profile = new_id();
    let idle = (0..9)
        .map(|_| fixture.session(&profile))
        .collect::<Vec<_>>();
    let active = fixture.session(&profile);
    fixture.reserve(&active, true, false);
    let unknown = fixture.session(&profile);
    let now = Instant::now();
    {
        let mut state = fixture.runtime.state();
        for (index, id) in idle.iter().enumerate() {
            let session = state.sessions.get_mut(id).unwrap();
            session.loaded = true;
            session.last_write = Some(now - Duration::from_secs(9 - index as u64));
        }
        for id in [&active, &unknown] {
            let session = state.sessions.get_mut(id).unwrap();
            session.loaded = true;
            session.last_write = Some(now - Duration::from_secs(120));
        }
        state.sessions.get_mut(&unknown).unwrap().set_turn(Turn {
            turn_id: new_id(),
            status: TurnStatus::Unknown,
            failure_code: None,
            reported_model: None,
        });
    }

    fixture.runtime.reap_leases();
    {
        let mut state = fixture.runtime.state();
        assert!(state.sessions[&idle[0]].lease_releasing);
        assert!(
            idle[1..]
                .iter()
                .all(|id| !state.sessions[id].lease_releasing)
        );
        assert!(!state.sessions[&active].lease_releasing);
        assert!(!state.sessions[&unknown].lease_releasing);
        state.sessions.get_mut(&idle[8]).unwrap().last_write = Some(now - Duration::from_secs(61));
    }

    fixture.runtime.reap_leases();
    let state = fixture.runtime.state();
    assert!(state.sessions[&idle[8]].lease_releasing);
    assert!(
        idle[1..8]
            .iter()
            .all(|id| !state.sessions[id].lease_releasing)
    );
    assert!(!state.sessions[&active].lease_releasing);
    assert!(!state.sessions[&unknown].lease_releasing);
}

#[test]
fn disconnect_keeps_only_dispatched_reservations_unknown_and_is_profile_scoped() {
    let fixture = Fixture::new();
    let profile = new_id();
    let reserved = fixture.session(&profile);
    let dispatched = fixture.session(&profile);
    let detached = fixture.session(&profile);
    let surviving = fixture.session(&new_id());
    let (_, reserved_op, _) = fixture.reserve(&reserved, false, false);
    let (dispatched_turn, dispatched_op, stop) = fixture.reserve(&dispatched, true, true);
    let (_, surviving_op, _) = fixture.reserve(&surviving, true, false);
    let release = new_id();
    {
        let mut state = fixture.runtime.state();
        let session = state.sessions.get_mut(&reserved).unwrap();
        session.loaded = true;
        session.preparing = true;
        session.lease_releasing = true;
        session.lease_release_id = Some(release.clone());
        let empty = state.sessions.get_mut(&detached).unwrap();
        empty.loaded = true;
        empty.fresh = true;
        empty.last_write = Some(Instant::now() - Duration::from_secs(61));
        fixture.runtime.native_disconnected(&mut state, &profile);
    }
    fixture
        .runtime
        .apply_release_outcome(&reserved, &release, true);
    assert!(!fixture.runtime.confirm_start(
        &dispatched,
        &identity("late native turn", Some(dispatched_turn.clone())),
        Some(&dispatched_turn),
        None,
        Some((TurnStatus::Completed, Vec::new())),
    ));
    fixture.runtime.reap_leases();
    assert_eq!(fixture.status(&reserved), TurnStatus::Failed);
    assert_eq!(fixture.status(&dispatched), TurnStatus::Unknown);
    assert_eq!(fixture.status(&surviving), TurnStatus::Starting);
    assert_eq!(fixture.receipt(&reserved_op), OperationStatus::Failed);
    assert_eq!(
        fixture.receipt(&dispatched_op),
        OperationStatus::OutcomeUnknown
    );
    assert_eq!(fixture.receipt(&surviving_op), OperationStatus::InProgress);
    assert_eq!(fixture.receipt(&stop.unwrap()), OperationStatus::Failed);
    let state = fixture.runtime.state();
    assert!(!state.sessions[&reserved].loaded);
    assert!(!state.sessions[&reserved].preparing);
    assert!(!state.sessions[&reserved].lease_releasing);
    assert!(!state.sessions.contains_key(&detached));
    assert!(state.sessions[&dispatched].active.is_none());
    assert!(state.store.active_turn(&reserved).unwrap().is_none());
    assert!(state.store.active_turn(&dispatched).unwrap().is_some());
}

#[test]
fn a_recovery_disconnected_before_dispatch_preserves_the_original_write_slot() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (previous, original_operation, _) = fixture.reserve(&session, true, false);
    let replacement = new_id();
    let operation = new_id();
    {
        let mut state = fixture.runtime.state();
        fixture.runtime.native_disconnected(&mut state, &profile);
        state
            .store
            .bind_turn(&session, &previous, "original-native-turn")
            .unwrap();
        let receipt = state
            .store
            .accept(
                "test",
                operation.clone(),
                b"continuation fixture",
                OperationDetails {
                    session_id: session.clone(),
                    turn_id: Some(replacement.clone()),
                    interaction_id: None,
                },
            )
            .unwrap();
        let cached = state.sessions.get_mut(&session).unwrap();
        cached.preparing = true;
        cached.set_turn(Turn {
            turn_id: replacement.clone(),
            status: TurnStatus::Starting,
            failure_code: None,
            reported_model: None,
        });
        cached.active = Some(ActiveTurn {
            id: replacement,
            supersedes: Some(previous.clone()),
            native: None,
            start: Operation {
                principal: "test".into(),
                receipt,
            },
            stop: None,
            dispatched: false,
            interrupt_target: None,
        });

        fixture.runtime.native_disconnected(&mut state, &profile);
        let cached = &state.sessions[&session];
        assert!(cached.can_recover());
        assert!(matches!(&cached.snapshot.turn, Some(turn)
            if turn.turn_id == previous && turn.status == TurnStatus::Unknown));
        assert_eq!(
            state.store.active_turn(&session).unwrap(),
            Some((
                previous.as_str().into(),
                Some("original-native-turn".into())
            ))
        );
    }
    assert_eq!(
        fixture.receipt(&original_operation),
        OperationStatus::OutcomeUnknown
    );
    assert_eq!(fixture.receipt(&operation), OperationStatus::Failed);
}

#[tokio::test]
async fn unknown_interaction_settlement_clears_pending_slot_and_ignores_late_resolution() {
    let fixture = Fixture::new();
    let profile = new_id();
    let session = fixture.session(&profile);
    let (turn, _, _) = fixture.reserve(&session, true, false);
    let identity = TurnIdentity {
        native_id: "native-turn".into(),
        public_hint: Some(turn.clone()),
    };
    fixture.send(&profile, started(identity.clone())).await;

    let (connection, mut events) = fixture.runtime.connect("test", Access::Control).unwrap();
    {
        let mut state = fixture.runtime.state();
        state.peers.get_mut(&connection.id).unwrap().methods = Some(vec![Method::OperationGet]);
        state
            .subscribe(&connection.id, new_id(), &session, None)
            .unwrap();
    }
    assert!(matches!(events.try_recv().unwrap(), Message::Response(_)));

    let handle = InteractionHandle::new("unknown-interaction".into());
    fixture
        .send(
            &profile,
            Event::InteractionRequested {
                session_id: "shared-native-session".into(),
                turn: identity.clone(),
                handle: handle.clone(),
                projection: Interaction::Approval {
                    interaction_id: new_id(),
                    turn_id: turn.clone(),
                    title: "Read file".into(),
                    reason: None,
                    expires_at: None,
                    allowed_decisions: vec![ApprovalDecision::AcceptOnce],
                },
            },
        )
        .await;
    assert!(matches!(events.try_recv().unwrap(), Message::Event(_)));

    let (interaction_id, operation) = {
        let mut state = fixture.runtime.state();
        let interaction_id = state.sessions[&session]
            .snapshot
            .interactions
            .first()
            .and_then(|item| match item {
                Interaction::Approval { interaction_id, .. } => Some(interaction_id.clone()),
                _ => None,
            })
            .unwrap();
        let operation_id = new_id();
        let receipt = state
            .store
            .accept(
                "test",
                operation_id.clone(),
                b"intent",
                OperationDetails {
                    session_id: session.clone(),
                    turn_id: Some(turn.clone()),
                    interaction_id: Some(interaction_id.clone()),
                },
            )
            .unwrap();
        let operation = Operation {
            principal: "test".into(),
            receipt,
        };
        state
            .sessions
            .get_mut(&session)
            .unwrap()
            .interactions
            .get_mut(&interaction_id)
            .unwrap()
            .dispatching = Some(operation.clone());
        (interaction_id, operation)
    };

    fixture
        .runtime
        .settle_interaction(session.clone(), interaction_id.clone(), operation, None);
    let Message::Event(event) = events.try_recv().unwrap() else {
        panic!("expected unknown closure event");
    };
    assert!(matches!(
        event.data.changes.as_slice(),
        [Change::InteractionClosed {
            interaction_id: closed,
            outcome: ClosureOutcome::Unknown,
            operation_id: None,
        }] if closed == &interaction_id
    ));
    {
        let state = fixture.runtime.state();
        assert!(state.sessions[&session].interactions.is_empty());
        assert!(state.sessions[&session].snapshot.interactions.is_empty());
    }

    // Late resolution must not emit a duplicate closure.
    fixture
        .send(
            &profile,
            Event::InteractionResolved {
                session_id: "shared-native-session".into(),
                handle,
                resolution: InteractionResolution::Responded,
            },
        )
        .await;
    assert!(events.try_recv().is_err());

    // Freed slot allows opening a new interaction.
    fixture
        .send(
            &profile,
            Event::InteractionRequested {
                session_id: "shared-native-session".into(),
                turn: identity,
                handle: InteractionHandle::new("next-interaction".into()),
                projection: Interaction::Approval {
                    interaction_id: new_id(),
                    turn_id: turn,
                    title: "Read another file".into(),
                    reason: None,
                    expires_at: None,
                    allowed_decisions: vec![ApprovalDecision::AcceptOnce],
                },
            },
        )
        .await;
    assert_eq!(
        fixture.runtime.state().sessions[&session]
            .interactions
            .len(),
        1
    );
}

#[test]
fn free_text_validation_rejects_whitespace_only_answers() {
    use omuvo_protocol::{Answer, InteractionResponse};

    let question_id = new_id();
    let interaction = Interaction::Input {
        interaction_id: new_id(),
        turn_id: new_id(),
        title: "Question".into(),
        reason: None,
        expires_at: None,
        questions: vec![Question::FreeText {
            question_id: question_id.clone(),
            prompt: "Enter text".into(),
        }],
    };
    let blank = InteractionResponse::Input {
        answers: vec![Answer {
            question_id: question_id.clone(),
            values: vec![Id::new("   ").unwrap()],
        }],
    };
    let error = crate::writes::interactions::check_response(&interaction, blank)
        .err()
        .expect("whitespace free-text answer should be rejected");
    assert_eq!(error.details.unwrap().reason, ErrorReason::InvalidAnswer);

    let valid = InteractionResponse::Input {
        answers: vec![Answer {
            question_id,
            values: vec![Id::new("ok").unwrap()],
        }],
    };
    assert!(crate::writes::interactions::check_response(&interaction, valid).is_ok());
}
