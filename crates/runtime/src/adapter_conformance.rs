use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use omuvo_protocol::{
    CatalogStatus, ErrorReason, Message, OperationReceipt, OperationStatus, Response,
    ResponseResult, SessionSubscribeResult, SubscriptionView, TimelineItem, ToolPolicy, TurnStatus,
    decode_message,
};
use serde_json::{Value, json};
use tokio::{
    process::Command,
    sync::mpsc,
    time::{sleep, timeout},
};

use crate::state::item_id;
use crate::{Access, AgentExecutables, Connection, Id, Runtime, new_id};

const ISOLATED_DIRECTORY: &str = "OMUVO_TEST_CONFORMANCE_DIRECTORY";
const DEADLINE: Duration = Duration::from_secs(8);

struct Directory(PathBuf);

impl Directory {
    fn create() -> Self {
        let path = env::temp_dir().join(format!("omuvo-adapter-conformance-{}", new_id().as_str()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}

fn executable(directory: &Path, name: &str, script: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Peer {
    connection: Connection,
    events: mpsc::Receiver<Message>,
}

impl Peer {
    async fn connect(runtime: &Runtime) -> Self {
        let (connection, events) = runtime.connect("conformance", Access::Control).unwrap();
        let mut peer = Self { connection, events };
        peer.call(
            "Protocol.hello",
            json!({
                "supportedVersions": ["1"],
                "requestedCapabilities": ["Agent.profiles", "Agent.inspect", "Session.list", "Session.create", "Session.subscribe", "Session.history", "Turn.start", "Turn.stop", "Operation.get"]
            }),
            None,
        )
        .await;
        peer
    }

    async fn request(&mut self, method: &str, params: Value, operation: Option<&Id>) -> Response {
        let id = new_id();
        let mut request = json!({
            "kind": "request", "requestId": id, "method": method, "params": params
        });
        if let Some(operation) = operation {
            request["operationId"] = json!(operation);
        }
        let Message::Request(request) = decode_message(request.to_string().as_bytes()).unwrap()
        else {
            unreachable!();
        };
        assert!(self.connection.request(request).await);
        timeout(DEADLINE, async {
            loop {
                match self
                    .events
                    .recv()
                    .await
                    .expect("connected conformance peer")
                {
                    Message::Response(Response::Success(reply)) if reply.request_id == id => {
                        return Response::Success(reply);
                    }
                    Message::Response(Response::Error(reply)) if reply.request_id == id => {
                        return Response::Error(reply);
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no response to {method}"))
    }

    async fn call(
        &mut self,
        method: &str,
        params: Value,
        operation: Option<&Id>,
    ) -> ResponseResult {
        match self.request(method, params, operation).await {
            Response::Success(reply) => reply.result,
            Response::Error(reply) => panic!("{method} failed: {:?}", reply.error),
        }
    }

    async fn succeeded(&mut self, operation: &Id) -> OperationReceipt {
        timeout(DEADLINE, async {
            loop {
                let ResponseResult::Receipt(receipt) = self
                    .call("Operation.get", json!({ "operationId": operation }), None)
                    .await
                else {
                    panic!("expected operation receipt");
                };
                match receipt.status {
                    OperationStatus::Succeeded => return receipt,
                    OperationStatus::Accepted | OperationStatus::InProgress => {}
                    status => panic!("unexpected operation status {status:?}: {receipt:?}"),
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("operation confirmation deadline")
    }

    async fn subscribe(&mut self, params: Value) -> SessionSubscribeResult {
        let ResponseResult::Subscribe(result) = self.call("Session.subscribe", params, None).await
        else {
            panic!("expected subscription result");
        };
        result
    }
}

async fn until(assertion: impl Fn() -> bool) {
    timeout(DEADLINE, async {
        while !assertion() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("conformance state transition deadline");
}

async fn start(runtime: &Runtime, peer: &mut Peer, session: &Id, text: &str) -> Id {
    let revision = runtime.state().sessions[session].snapshot.revision.clone();
    let operation = new_id();
    peer.call(
        "Turn.start",
        json!({ "sessionId": session, "expectedRevision": revision, "text": text }),
        Some(&operation),
    )
    .await;
    peer.succeeded(&operation)
        .await
        .details
        .unwrap()
        .turn_id
        .unwrap()
}

struct AgentFixture<'a> {
    profile: &'a str,
    tool_policy: ToolPolicy,
    journal: PathBuf,
    gate: PathBuf,
    exits: Option<PathBuf>,
}

impl AgentFixture<'_> {
    fn pids(&self) -> Vec<u32> {
        fs::read_to_string(&self.journal)
            .unwrap()
            .lines()
            .map(|line| line.parse().unwrap())
            .collect()
    }

    async fn check(&self, runtime: &Runtime) {
        let mut first = Peer::connect(runtime).await;
        let ResponseResult::AgentInspect(capabilities) = first
            .call("Agent.inspect", json!({ "profileId": self.profile }), None)
            .await
        else {
            panic!("expected profile inspection");
        };
        assert_eq!(capabilities.profile_id.as_str(), self.profile);
        assert_eq!(capabilities.policy, self.tool_policy);
        assert_eq!(capabilities.tools, self.tool_policy != ToolPolicy::Disabled);
        assert_eq!(capabilities.model_status, CatalogStatus::Unsupported);
        assert!(capabilities.models.is_empty());
        assert!(capabilities.commands.is_empty());
        assert!(!capabilities.mcp && !capabilities.skills);
        let create = new_id();
        first
            .call(
                "Session.create",
                json!({ "profileId": self.profile }),
                Some(&create),
            )
            .await;
        let session = first.succeeded(&create).await.details.unwrap().session_id;
        let initial = first.subscribe(json!({ "sessionId": session })).await;
        let revision = runtime.state().sessions[&session].snapshot.revision.clone();
        let denied = first
            .request(
                "Turn.start",
                json!({
                    "sessionId": session, "expectedRevision": revision,
                    "text": "must not dispatch", "model": "not-in-catalog",
                }),
                Some(&new_id()),
            )
            .await;
        assert!(
            matches!(denied, Response::Error(error) if error.error.details.as_ref()
            .is_some_and(|details| details.reason == ErrorReason::AgentCapabilityUnavailable))
        );
        if self.exits.is_some() {
            assert!(
                !self.journal.exists(),
                "{} started before first turn",
                self.profile
            );
        }
        let first_turn = start(runtime, &mut first, &session, "conformance wait").await;
        let before = self.pids();
        assert_eq!(before.len(), 1, "{} first process", self.profile);
        let native = {
            let mut state = runtime.state();
            let selected = state.sessions.get_mut(&session).unwrap();
            selected.last_write = Some(Instant::now() - Duration::from_secs(61));
            assert_eq!(selected.snapshot.session.profile_id.as_str(), self.profile);
            selected.native.clone()
        };
        drop(first);
        runtime.reap_leases();
        assert!(!runtime.state().sessions[&session].lease_releasing);
        let mut second = Peer::connect(runtime).await;
        let attached = second
            .subscribe(json!({ "sessionId": session, "cursor": initial.cursor }))
            .await;
        assert!(matches!(attached.view, SubscriptionView::Resume {}));
        let revision = runtime.state().sessions[&session].snapshot.revision.clone();
        let rejected = second
            .request(
                "Turn.start",
                json!({
                    "sessionId": session,
                    "expectedRevision": revision,
                    "text": "conflicting start"
                }),
                Some(&new_id()),
            )
            .await;
        assert!(
            matches!(rejected, Response::Error(reply) if reply.error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionBusy))
        );
        fs::write(&self.gate, []).unwrap();
        expect_completed(runtime, &session, &first_turn).await;
        let second_turn = start(runtime, &mut second, &session, "conformance second").await;
        expect_completed(runtime, &session, &second_turn).await;
        assert_ne!(first_turn, second_turn);
        assert_eq!(self.pids(), before, "{} second process", self.profile);

        runtime
            .state()
            .sessions
            .get_mut(&session)
            .unwrap()
            .last_write = Some(Instant::now() - Duration::from_secs(61));
        runtime.reap_leases();
        until(|| !runtime.state().sessions[&session].loaded).await;
        if let Some(exits) = &self.exits {
            assert_eq!(
                fs::read_to_string(exits).unwrap().trim(),
                before[0].to_string(),
                "{} release must confirm exit",
                self.profile
            );
        }
        let third_turn = start(runtime, &mut second, &session, "conformance resumed").await;
        expect_completed(runtime, &session, &third_turn).await;
        assert_ne!(second_turn, third_turn);
        let after = self.pids();
        if self.exits.is_none() {
            assert_eq!(
                after, before,
                "Codex keeps its app-server across thread unload"
            );
        } else {
            assert_eq!(after.len(), 2);
            assert_eq!(after[0], before[0]);
            assert_ne!(after[1], before[0], "{} resumed process", self.profile);
        }
        {
            let state = runtime.state();
            let selected = &state.sessions[&session];
            assert_eq!(selected.native, native);
            assert_eq!(selected.snapshot.session.profile_id.as_str(), self.profile);
            assert!(selected.loaded);
        }
        let history = runtime
            .agent(self.profile)
            .unwrap()
            .binding()
            .unwrap()
            .backend
            .read(&native)
            .await;
        let Ok(history) = history else {
            panic!("could not read original {} history", self.profile);
        };
        assert_eq!(history.session.id, native);
        assert_eq!(
            history
                .turns
                .iter()
                .flat_map(|turn| &turn.items)
                .filter_map(|item| match &item.projection {
                    TimelineItem::User { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [
                "conformance wait",
                "conformance second",
                "conformance resumed"
            ],
            "{} original history",
            self.profile
        );
        let anchor = {
            let state = runtime.state();
            let timeline = &state.sessions[&session].snapshot.timeline;
            timeline
                .items
                .iter()
                .find(|item| matches!(item, TimelineItem::User { turn_id, .. } if *turn_id == third_turn))
                .map(item_id)
                .cloned()
                .expect("current turn has a stable user item")
        };
        let ResponseResult::History(page) = second
            .call(
                "Session.history",
                json!({ "sessionId": session, "beforeItemId": anchor }),
                None,
            )
            .await
        else {
            panic!("expected history page");
        };
        assert_eq!(page.before_item_id, anchor);
        assert_eq!(
            page.timeline
                .items
                .iter()
                .filter_map(|item| match item {
                    TimelineItem::User { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            ["conformance wait", "conformance second"],
            "{} older page with live anchor",
            self.profile
        );
        assert_eq!(self.pids(), after, "{} history process reuse", self.profile);
    }
}

async fn expect_completed(runtime: &Runtime, session: &Id, turn: &Id) {
    until(|| {
        let state = runtime.state();
        state.sessions[session]
            .snapshot
            .turn
            .as_ref()
            .is_some_and(|current| {
                current.turn_id == *turn && current.status == TurnStatus::Completed
            })
    })
    .await;
}

async fn check_pi_stop_recovery(executable: &Path, directory: &Path) {
    let workspace = directory.join("project");
    let state_directory = directory.join("stop-recovery-state");
    let open = || {
        Runtime::open_configured_agents(
            AgentExecutables {
                pi: Some(executable),
                ..AgentExecutables::default()
            },
            &workspace,
            &state_directory,
        )
    };
    let runtime = open().await.unwrap();
    let mut peer = Peer::connect(&runtime).await;
    let create = new_id();
    peer.call(
        "Session.create",
        json!({ "profileId": "pi" }),
        Some(&create),
    )
    .await;
    let session = peer.succeeded(&create).await.details.unwrap().session_id;
    peer.subscribe(json!({ "sessionId": session })).await;
    let turn = start(&runtime, &mut peer, &session, "conformance stop").await;
    let stop = new_id();
    peer.call(
        "Turn.stop",
        json!({ "sessionId": session, "turnId": turn }),
        Some(&stop),
    )
    .await;
    peer.succeeded(&stop).await;

    let native = runtime.state().sessions[&session].native.clone();
    let binding = runtime.agent("pi").unwrap().binding().unwrap();
    let Ok(history) = binding.backend.read(&native).await else {
        panic!("could not read Pi history after stop");
    };
    let native_turn = history.turns.last().unwrap();
    assert_eq!(native_turn.status, TurnStatus::Unknown);
    assert_ne!(native_turn.identity.native_id, turn.as_str());

    let mut observer = Peer::connect(&runtime).await;
    let live = observer.subscribe(json!({ "sessionId": session })).await;
    let SubscriptionView::Snapshot { snapshot, .. } = live.view else {
        panic!("expected a snapshot after a confirmed stop");
    };
    assert!(
        matches!(snapshot.turn, Some(current) if current.turn_id == turn && current.status == TurnStatus::Stopped)
    );
    drop(observer);
    drop(peer);
    drop(runtime);
    let runtime = timeout(DEADLINE, async {
        loop {
            match open().await {
                Err(crate::StartupError::StateInUse) => sleep(Duration::from_millis(10)).await,
                result => break result.unwrap(),
            }
        }
    })
    .await
    .expect("Runtime restart deadline");
    let mut peer = Peer::connect(&runtime).await;
    let reopened = peer.subscribe(json!({ "sessionId": session })).await;
    let SubscriptionView::Snapshot { snapshot, .. } = reopened.view else {
        panic!("expected reconstructed snapshot");
    };
    assert!(
        matches!(snapshot.turn, Some(current) if current.turn_id == turn && current.status == TurnStatus::Stopped)
    );
    peer.succeeded(&stop).await;
    let next = start(&runtime, &mut peer, &session, "continue after stop").await;
    expect_completed(&runtime, &session, &next).await;
    assert_ne!(next, turn);
    assert_eq!(runtime.state().sessions[&session].native, native);
}

#[tokio::test]
async fn adapter_conformance() {
    let directory = Directory::create();
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "adapter_conformance::run_isolated",
            "--ignored",
            "--nocapture",
        ])
        .kill_on_drop(true)
        .env_clear()
        .env("PATH", env::var_os("PATH").expect("node on PATH"))
        .env("HOME", &directory.0)
        .env("TMPDIR", &directory.0)
        .env(ISOLATED_DIRECTORY, &directory.0)
        .env("CLAUDE_CONFIG_DIR", directory.0.join("claude-config"))
        .env("PI_CODING_AGENT_DIR", directory.0.join("pi-config"))
        .env(
            "PI_CODING_AGENT_SESSION_DIR",
            directory.0.join("pi-sessions"),
        );
    let output = timeout(Duration::from_secs(60), command.output())
        .await
        .expect("isolated conformance exceeded its deadline")
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
#[ignore = "invoked by adapter_conformance with isolated Agent configuration"]
async fn run_isolated() {
    let isolated = env::var_os(ISOLATED_DIRECTORY).expect("isolated Agent configuration");
    let directory = Path::new(&isolated);
    for name in ["project", "claude-config", "pi-config", "pi-sessions"] {
        fs::create_dir(directory.join(name)).unwrap();
    }
    let codex = executable(
        directory,
        "codex",
        include_str!("../tests/fixtures/conformance-codex.mjs"),
    );
    let claude = executable(
        directory,
        "claude",
        include_str!("../../adapters/claude/fixtures/claude.mjs"),
    );
    let pi = executable(
        directory,
        "pi",
        include_str!("../tests/fixtures/conformance-pi.mjs"),
    );
    let executables = AgentExecutables {
        codex: Some(&codex),
        claude: Some(&claude),
        pi: Some(&pi),
    };
    let runtime = Runtime::open_configured_agents(
        executables,
        &directory.join("project"),
        &directory.join("state"),
    )
    .await
    .unwrap();
    let cases = [
        AgentFixture {
            profile: "codex",
            tool_policy: ToolPolicy::ReadOnly,
            journal: directory.join("codex-pids"),
            gate: directory.join("codex-continue"),
            exits: None,
        },
        AgentFixture {
            profile: "claude",
            tool_policy: ToolPolicy::Disabled,
            journal: directory.join("claude-config/fixture-pids"),
            gate: directory.join("claude-config/conformance-continue"),
            exits: Some(directory.join("claude-config/fixture-exits")),
        },
        AgentFixture {
            profile: "pi",
            tool_policy: ToolPolicy::Disabled,
            journal: directory.join("pi-config/fixture-pids"),
            gate: directory.join("pi-config/conformance-continue"),
            exits: Some(directory.join("pi-config/fixture-exits")),
        },
    ];
    assert_eq!(runtime.0.agents.len(), cases.len());
    for case in cases {
        case.check(&runtime).await;
    }
    check_empty_session_reclamation(&runtime).await;
    check_pi_stop_recovery(&pi, directory).await;
    check_codex_supervision(&claude, directory).await;
}

async fn check_codex_supervision(claude: &Path, directory: &Path) {
    let codex = executable(
        directory,
        "codex-supervised",
        include_str!("../tests/fixtures/supervision-codex.mjs"),
    );
    let runtime = Runtime::open_agents(
        Some(&codex),
        Some(claude),
        &directory.join("project"),
        &directory.join("supervision-state"),
    )
    .await
    .unwrap();
    let profile = Id::new("codex").unwrap();
    let initial = runtime.profile_health(&profile).unwrap();
    let mut peer = Peer::connect(&runtime).await;
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let operation = new_id();
        peer.call(
            "Session.create",
            json!({ "profileId": profile }),
            Some(&operation),
        )
        .await;
        sessions.push(peer.succeeded(&operation).await.details.unwrap().session_id);
    }
    let idle = &sessions[0];
    let interrupted = &sessions[1];
    let native = runtime.state().sessions[idle].native.clone();
    let known = start(&runtime, &mut peer, idle, "persist before disconnect").await;
    expect_completed(&runtime, idle, &known).await;
    let original = peer.subscribe(json!({ "sessionId": idle })).await;
    let interrupt = new_id();
    let interrupted_revision = runtime.state().sessions[interrupted]
        .snapshot
        .revision
        .clone();
    let params = json!({
        "sessionId": interrupted,
        "expectedRevision": interrupted_revision,
        "text": "disconnect after dispatch"
    });
    peer.call("Turn.start", params.clone(), Some(&interrupt))
        .await;
    until(|| !runtime.profile_health(&profile).unwrap().available).await;
    {
        let state = runtime.state();
        assert!(!state.sessions[idle].loaded);
        assert!(state.store.active_turn(interrupted).unwrap().is_some());
        assert_eq!(
            state.sessions[interrupted]
                .snapshot
                .turn
                .as_ref()
                .unwrap()
                .status,
            TurnStatus::Unknown
        );
    }

    let (connection, events) = runtime.connect("conformance", Access::Control).unwrap();
    let mut second = Peer { connection, events };
    let ResponseResult::Hello(hello) = second
        .call(
            "Protocol.hello",
            json!({
                "supportedVersions": ["1"],
                "requestedCapabilities": ["Agent.profiles", "Operation.get", "Session.create"]
            }),
            None,
        )
        .await
    else {
        panic!("expected profile discovery");
    };
    let discovered = hello.profiles.unwrap();
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].profile_id.as_str(), "claude");
    let disconnected = peer
        .subscribe(json!({ "sessionId": idle, "cursor": original.cursor }))
        .await;
    assert!(matches!(disconnected.view, SubscriptionView::Resume {}));
    let Response::Error(unavailable) = second
        .request("Session.create", json!({}), Some(&new_id()))
        .await
    else {
        panic!("default create must remain bound to Codex");
    };
    assert_eq!(
        unavailable.error.details.unwrap().reason,
        ErrorReason::AgentUnavailable
    );

    let create = new_id();
    peer.call(
        "Session.create",
        json!({ "profileId": "claude" }),
        Some(&create),
    )
    .await;
    let healthy = peer.succeeded(&create).await.details.unwrap().session_id;
    let turn = start(&runtime, &mut peer, &healthy, "conformance answer").await;
    expect_completed(&runtime, &healthy, &turn).await;
    let ResponseResult::SessionList(page) = peer.call("Session.list", json!({}), None).await else {
        panic!("expected session discovery from the healthy profile");
    };
    assert!(
        page.sessions
            .iter()
            .any(|summary| summary.session_id == healthy)
    );

    fs::write(directory.join("codex-supervision-recover"), "").unwrap();
    until(|| {
        runtime
            .profile_health(&profile)
            .is_some_and(|health| health.available && health.generation > initial.generation)
    })
    .await;
    let reattached = peer
        .subscribe(json!({ "sessionId": idle, "cursor": disconnected.cursor }))
        .await;
    assert!(matches!(reattached.view, SubscriptionView::Resume {}));
    let next = start(&runtime, &mut peer, idle, "resume after disconnect").await;
    expect_completed(&runtime, idle, &next).await;
    assert_ne!(next, known);
    assert_eq!(runtime.state().sessions[idle].native, native);

    let ResponseResult::Receipt(retry) = peer.call("Turn.start", params, Some(&interrupt)).await
    else {
        panic!("expected the original receipt");
    };
    assert_eq!(retry.status, OperationStatus::OutcomeUnknown);
    let revision = runtime.state().sessions[interrupted]
        .snapshot
        .revision
        .clone();
    let Response::Error(blocked) = peer.request(
        "Turn.start",
        json!({ "sessionId": interrupted, "expectedRevision": revision, "text": "must not send" }),
        Some(&new_id()),
    ).await else {
        panic!("a disconnected write without terminal evidence must stay blocked");
    };
    assert_eq!(
        blocked.error.details.unwrap().reason,
        ErrorReason::SessionBusy
    );
    assert_eq!(
        fs::read_to_string(directory.join("codex-supervision-writes")).unwrap(),
        "persist before disconnect\ndisconnect after dispatch\nresume after disconnect\n"
    );
    let journal = fs::read_to_string(directory.join("codex-supervision-processes")).unwrap();
    let pids = journal.lines().collect::<Vec<_>>();
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[0], pids[1]);
}

async fn check_empty_session_reclamation(runtime: &Runtime) {
    let mut peer = Peer::connect(runtime).await;
    let mut abandoned = Vec::new();
    for index in 0..16 {
        let operation = new_id();
        peer.call(
            "Session.create",
            json!({ "profileId": "claude" }),
            Some(&operation),
        )
        .await;
        let id = peer.succeeded(&operation).await.details.unwrap().session_id;
        if index == 0 {
            let revision = runtime.state().sessions[&id].snapshot.revision.clone();
            let operation = new_id();
            peer.call(
                "Turn.start",
                json!({ "sessionId": id, "expectedRevision": revision, "text": "reject" }),
                Some(&operation),
            )
            .await;
            until(|| {
                runtime.state().sessions[&id]
                    .snapshot
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.status == TurnStatus::Failed)
            })
            .await;
        }
        abandoned.push(id);
    }
    let blocked = peer
        .request(
            "Session.create",
            json!({ "profileId": "pi" }),
            Some(&new_id()),
        )
        .await;
    assert!(
        matches!(blocked, Response::Error(reply) if reply.error.code == omuvo_protocol::ErrorCode::ResourceExhausted)
    );
    let native = {
        let mut state = runtime.state();
        for id in &abandoned {
            state.sessions.get_mut(id).unwrap().last_write =
                Some(Instant::now() - Duration::from_secs(61));
        }
        state.sessions[&abandoned[0]].native.clone()
    };
    runtime.reap_leases();
    until(|| {
        let state = runtime.state();
        abandoned.iter().all(|id| !state.sessions.contains_key(id))
    })
    .await;
    assert!(matches!(
        runtime.agent("claude").unwrap().binding().unwrap().backend.read(&native).await,
        Err(crate::agents::Error::Failed(error))
        if error.details.as_ref().is_some_and(|details| details.reason == ErrorReason::SessionMissing)
    ));
    let operation = new_id();
    peer.call(
        "Session.create",
        json!({ "profileId": "pi" }),
        Some(&operation),
    )
    .await;
    peer.succeeded(&operation).await;
}
