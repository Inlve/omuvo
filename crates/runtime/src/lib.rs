mod agents;
mod history;
mod native;
mod prompt;
#[cfg(feature = "server")]
pub mod server;
mod state;
mod store;
mod workbench;
mod writes;

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};

use omuvo_agent_core::{Action, Event};
use omuvo_claude_adapter::ClaudeAdapter;
use omuvo_pi_adapter::PiAdapter;
use omuvo_protocol::{
    AGENT_PROFILE_STATUS_CAPABILITY, AGENT_PROFILES_CAPABILITY, AgentProfile, Capability, Closed,
    ErrorCode, ErrorDetails, ErrorReason, ErrorResponse, HelloResult, Id, Limits, Message, Method,
    NegotiationError, PositiveSafeInteger, ProfileStatus, Request, Response, ResponseKind,
    ResponseResult, SESSION_ACTIVITY_CAPABILITY, SESSION_MODEL_CAPABILITY,
    SessionUnsubscribeResult, Version, WireError, negotiate_v1,
};
use tokio::sync::{Semaphore, mpsc};

use agents::{Agent, Backend, LEGACY_PROFILE, Restart};
use state::{Result, State, success, within_message_budget};
use store::Store;

const READ_METHODS: &[Method] = &[
    Method::SessionList,
    Method::SessionHistory,
    Method::SessionSubscribe,
    Method::SessionUnsubscribe,
];
const CONTROL_METHODS: &[Method] = &[
    Method::WorkbenchRead,
    Method::WorkbenchSave,
    Method::AgentInspect,
    Method::SessionList,
    Method::SessionHistory,
    Method::SessionSubscribe,
    Method::SessionUnsubscribe,
    Method::OperationGet,
    Method::SessionCreate,
    Method::TurnStart,
    Method::TurnContinueAfterUnknown,
    Method::TurnStartImage,
    Method::TurnStop,
    Method::InteractionRespond,
];
type ConnectionID = Id;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Control,
    Observe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupError {
    Adapter,
    InvalidWorkspace,
    State,
    StateInUse,
}

impl fmt::Display for StartupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Adapter => "no configured Agent adapter is available",
            Self::InvalidWorkspace => "workspace cannot be verified",
            Self::State => "private runtime state is unavailable",
            Self::StateInUse => "another runtime is using this state directory",
        })
    }
}

impl std::error::Error for StartupError {}

#[derive(Clone)]
pub struct Runtime(Arc<Core>);

struct Core {
    state: Mutex<State>,
    agents: Vec<Agent>,
    workspace: Workspace,
    history_reads: Semaphore,
}

pub struct Connection {
    runtime: Runtime,
    id: ConnectionID,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AgentExecutables<'a> {
    pub codex: Option<&'a Path>,
    pub claude: Option<&'a Path>,
    pub pi: Option<&'a Path>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileHealth {
    pub generation: u64,
    pub available: bool,
}

type NativeEvents = (u64, mpsc::Receiver<Event>);
const INITIAL_RESTART_DELAY: Duration = Duration::from_millis(250);
const MAX_RESTART_DELAY: Duration = Duration::from_secs(60);
const MAX_CONSECUTIVE_RESTARTS: u32 = 20;
const STABLE_PROCESS_UPTIME: Duration = Duration::from_secs(30);

impl Runtime {
    pub async fn open(
        executable: &Path,
        workspace: &Path,
        state_directory: &Path,
    ) -> std::result::Result<Self, StartupError> {
        Self::open_agents(Some(executable), None, workspace, state_directory).await
    }

    pub async fn open_agents(
        codex: Option<&Path>,
        claude: Option<&Path>,
        workspace: &Path,
        state_directory: &Path,
    ) -> std::result::Result<Self, StartupError> {
        Self::open_configured_agents(
            AgentExecutables {
                codex,
                claude,
                ..AgentExecutables::default()
            },
            workspace,
            state_directory,
        )
        .await
    }

    pub async fn open_configured_agents(
        executables: AgentExecutables<'_>,
        workspace: &Path,
        state_directory: &Path,
    ) -> std::result::Result<Self, StartupError> {
        Self::probe_agents(executables, workspace, state_directory, true).await
    }

    pub async fn discover_agents(
        workspace: &Path,
        state_directory: &Path,
    ) -> std::result::Result<Self, StartupError> {
        Self::probe_agents(
            AgentExecutables {
                codex: Some(Path::new("codex")),
                claude: Some(Path::new("claude")),
                pi: Some(Path::new("pi")),
            },
            workspace,
            state_directory,
            false,
        )
        .await
    }

    async fn probe_agents(
        executables: AgentExecutables<'_>,
        workspace: &Path,
        state_directory: &Path,
        report_initial_failures: bool,
    ) -> std::result::Result<Self, StartupError> {
        let workspace = Workspace::pin(workspace).ok_or(StartupError::InvalidWorkspace)?;
        let store = Store::open(state_directory)?;
        let mut state = State::new(store, workspace.clone()).map_err(|_| StartupError::State)?;
        let mut agents = Vec::new();
        let mut event_streams = Vec::new();
        let (codex_res, claude_res, pi_res) = tokio::join!(
            async {
                if let Some(executable) = executables.codex {
                    let restart = Restart::Codex(executable.to_path_buf());
                    let opened = restart.open().await.ok();
                    Some((restart, opened))
                } else {
                    None
                }
            },
            async {
                if let Some(executable) = executables.claude {
                    Some(ClaudeAdapter::open(executable, &workspace.path).await.ok())
                } else {
                    None
                }
            },
            async {
                if let Some(executable) = executables.pi {
                    Some(PiAdapter::open(executable, &workspace.path).await.ok())
                } else {
                    None
                }
            }
        );
        if let Some((restart, opened)) = codex_res {
            let profile = omuvo_codex_adapter::default_profile();
            if let Some((backend, events)) = opened {
                event_streams.push((profile.id.clone(), (1, events), Some(restart)));
                agents.push(Agent::new(profile, backend));
            } else if report_initial_failures {
                state.unavailable_profiles.push(profile);
            }
        }
        if let Some(opened) = claude_res {
            if let Some((adapter, events)) = opened {
                let profile = adapter.profile();
                event_streams.push((profile.id.clone(), (1, events), None));
                agents.push(Agent::new(profile, Backend::Claude(adapter)));
            } else if report_initial_failures {
                state
                    .unavailable_profiles
                    .push(omuvo_claude_adapter::default_profile());
            }
        }
        if let Some(opened) = pi_res {
            let profile = omuvo_pi_adapter::default_profile();
            if let Some((adapter, events)) = opened {
                event_streams.push((profile.id.clone(), (1, events), None));
                agents.push(Agent::new(profile, Backend::Pi(adapter)));
            } else if report_initial_failures {
                state.unavailable_profiles.push(profile);
            }
        }
        if agents.is_empty() {
            return Err(StartupError::Adapter);
        }
        let runtime = Self(Arc::new(Core {
            state: Mutex::new(state),
            agents,
            workspace,
            history_reads: Semaphore::new(2),
        }));
        for (profile, mut stream, restart) in event_streams {
            let core = Arc::downgrade(&runtime.0);
            tokio::spawn(async move {
                let mut delay = INITIAL_RESTART_DELAY;
                let mut consecutive_restarts = 0u32;
                loop {
                    let opened = Instant::now();
                    Self::run_native_events(&core, &profile, stream.0, stream.1).await;
                    let Some(restart) = restart.as_ref() else {
                        break;
                    };
                    if opened.elapsed() >= STABLE_PROCESS_UPTIME {
                        delay = INITIAL_RESTART_DELAY;
                        consecutive_restarts = 0;
                    }
                    let Some(replacement) = Self::restart_native(
                        &core,
                        &profile,
                        restart,
                        &mut delay,
                        &mut consecutive_restarts,
                    )
                    .await
                    else {
                        break;
                    };
                    stream = replacement;
                }
            });
        }
        let core = Arc::downgrade(&runtime.0);
        tokio::spawn(async move {
            let mut maintenance = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                maintenance.tick().await;
                let Some(core) = core.upgrade() else { break };
                Self(core).reap_leases();
            }
        });
        Ok(runtime)
    }

    async fn run_native_events(
        core: &Weak<Core>,
        profile: &Id,
        generation: u64,
        mut events: mpsc::Receiver<Event>,
    ) {
        while let Some(event) = events.recv().await {
            let Some(core) = core.upgrade() else { return };
            let runtime = Self(core);
            let Some(binding) = runtime
                .agent(profile.as_str())
                .and_then(|agent| agent.binding().ok())
                .filter(|binding| binding.generation == generation)
            else {
                return;
            };
            runtime.native_event(profile, event, Some(&binding)).await;
        }
        if let Some(core) = core.upgrade() {
            Self(core).retire_native(profile, generation);
        }
    }

    async fn restart_native(
        core: &Weak<Core>,
        profile: &Id,
        restart: &Restart,
        delay: &mut Duration,
        consecutive_restarts: &mut u32,
    ) -> Option<NativeEvents> {
        loop {
            if *consecutive_restarts >= MAX_CONSECUTIVE_RESTARTS {
                return None;
            }
            tokio::time::sleep(*delay).await;
            if core.strong_count() == 0 {
                return None;
            }
            *consecutive_restarts += 1;
            *delay = (*delay * 2).min(MAX_RESTART_DELAY);
            if let Ok((backend, events)) = restart.open().await {
                let runtime = Self(core.upgrade()?);
                let _state = runtime.state();
                let generation = runtime.agent(profile.as_str())?.replace(backend);
                return Some((generation, events));
            }
        }
    }

    pub fn profile_health(&self, profile: &Id) -> Option<ProfileHealth> {
        let state = self.state();
        self.agent(profile.as_str()).map(Agent::health).or_else(|| {
            state
                .unavailable_profiles
                .iter()
                .any(|entry| &entry.id == profile)
                .then_some(ProfileHealth {
                    generation: 0,
                    available: false,
                })
        })
    }

    fn agent(&self, profile: &str) -> Option<&Agent> {
        self.0
            .agents
            .iter()
            .find(|agent| agent.profile.id.as_str() == profile)
    }

    fn require_action(&self, profile_id: Option<&Id>, action: Action) -> Result<&Agent> {
        let agent = match profile_id {
            Some(id) => self.agent(id.as_str()),
            None => self.agent(LEGACY_PROFILE),
        };
        let agent = agent
            .filter(|agent| agent.profile.supports(action))
            .ok_or_else(|| reason(ErrorReason::AgentCapabilityUnavailable))?;
        if !agent.health().available {
            return Err(reason(ErrorReason::AgentUnavailable));
        }
        if !agent.supports(action) {
            return Err(reason(ErrorReason::AgentCapabilityUnavailable));
        }
        Ok(agent)
    }

    pub fn connect(
        &self,
        principal: &str,
        access: Access,
    ) -> std::result::Result<(Connection, mpsc::Receiver<Message>), ErrorCode> {
        let (id, receiver) = self.state().connect(principal, access)?;
        Ok((
            Connection {
                runtime: self.clone(),
                id,
            },
            receiver,
        ))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .state
            .lock()
            .expect("runtime state mutex is not poisoned")
    }

    fn profile_status(
        &self,
        state: &State,
        methods: &[Method],
        failed: &[Id],
    ) -> Vec<ProfileStatus> {
        self.0
            .agents
            .iter()
            .map(|agent| (&agent.profile, Some(agent)))
            .chain(
                state
                    .unavailable_profiles
                    .iter()
                    .map(|profile| (profile, None)),
            )
            .map(|(profile, agent)| {
                let available = agent.is_some_and(|agent| agent.health().available);
                ProfileStatus {
                    profile_id: profile.id.clone(),
                    agent_kind: profile.agent_kind.into(),
                    label: profile.label.into(),
                    available,
                    capabilities: methods
                        .iter()
                        .copied()
                        .filter(|method| {
                            available && agent.is_some_and(|agent| agent.supports_method(*method))
                        })
                        .map(capability)
                        .collect(),
                    history_unavailable: methods.contains(&Method::SessionList)
                        && profile.supports(Action::ListHistory)
                        && (!available || failed.contains(&profile.id)),
                }
            })
            .collect()
    }

    async fn route(&self, peer: &ConnectionID, request: Request) -> Result<Option<ResponseResult>> {
        if let Request::Hello {
            request_id, params, ..
        } = request
        {
            let mut state = self.state();
            let client = state
                .peers
                .get(peer)
                .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
            if client.methods.is_some() {
                return Err(public_error(ErrorCode::Conflict));
            }
            let allowed = match client.access {
                Access::Control => CONTROL_METHODS,
                Access::Observe => READ_METHODS,
            };
            let discovers_profiles = params
                .requested_capabilities
                .iter()
                .any(|capability| capability.as_str() == AGENT_PROFILES_CAPABILITY);
            let reports_profile_status = params
                .requested_capabilities
                .iter()
                .any(|capability| capability.as_str() == AGENT_PROFILE_STATUS_CAPABILITY);
            let allowed = allowed
                .iter()
                .copied()
                .filter(|method| {
                    *method != Method::SessionCreate
                        || self.0.agents.iter().any(|agent| {
                            (discovers_profiles
                                || reports_profile_status
                                || agent.profile.id.as_str() == LEGACY_PROFILE)
                                && (reports_profile_status || agent.health().available)
                                && agent.supports_method(*method)
                        })
                })
                .filter(|method| {
                    self.0
                        .agents
                        .iter()
                        .any(|agent| agent.supports_method(*method))
                })
                .collect::<Vec<_>>();
            let selected = negotiate_v1(
                &params
                    .supported_versions
                    .iter()
                    .map(Id::as_str)
                    .collect::<Vec<_>>(),
                &params
                    .requested_capabilities
                    .iter()
                    .map(Id::as_str)
                    .collect::<Vec<_>>(),
                &allowed,
            )
            .map_err(|error| {
                public_error(match error {
                    NegotiationError::InvalidRequest => ErrorCode::InvalidRequest,
                    NegotiationError::IncompatibleVersion => ErrorCode::IncompatibleVersion,
                })
            })?;
            let capabilities = selected.iter().copied().map(capability).collect();
            let profile_status =
                reports_profile_status.then(|| self.profile_status(&state, &selected, &[]));
            let activity = (selected.contains(&Method::SessionList)
                && selected.contains(&Method::SessionSubscribe)
                && params
                    .requested_capabilities
                    .iter()
                    .any(|capability| capability.as_str() == SESSION_ACTIVITY_CAPABILITY))
            .then(|| state.activity_snapshot());
            let result = ResponseResult::Hello(HelloResult {
                version: Version::V1,
                capabilities,
                profiles: discovers_profiles
                    .then(|| {
                        self.0
                            .agents
                            .iter()
                            .filter(|agent| agent.health().available)
                            .map(|agent| AgentProfile {
                                profile_id: agent.profile.id.clone(),
                                agent_kind: agent.profile.agent_kind.into(),
                                label: agent.profile.label.into(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .filter(|profiles| !profiles.is_empty()),
                profile_status,
                activity: activity.clone(),
                limits: Limits {
                    max_control_message_bytes: PositiveSafeInteger::new(
                        omuvo_protocol::MAX_CONTROL_MESSAGE_BYTES as u64,
                    )
                    .expect("control message budget is a safe integer"),
                },
            });
            let response = success(request_id, result);
            if !within_message_budget(&response) {
                return Err(public_error(ErrorCode::ResourceExhausted));
            }
            if state.deliver(peer, response) {
                let client = state.peers.get_mut(peer).expect("negotiating peer exists");
                client.reports_profile_status = reports_profile_status;
                client.reports_model = selected.contains(&Method::SessionSubscribe)
                    && params
                        .requested_capabilities
                        .iter()
                        .any(|name| name.as_str() == SESSION_MODEL_CAPABILITY);
                client.methods = Some(selected);
                client.activity = activity.map(|entries| {
                    entries
                        .into_iter()
                        .map(|entry| (entry.session_id.clone(), entry))
                        .collect()
                });
            }
            return Ok(None);
        }
        let (principal, reports_profile_status) = {
            let state = self.state();
            let client = state
                .peers
                .get(peer)
                .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
            let methods = client
                .methods
                .as_ref()
                .ok_or_else(|| public_error(ErrorCode::HandshakeRequired))?;
            if !request
                .method()
                .is_some_and(|method| methods.contains(&method))
            {
                return Err(public_error(ErrorCode::UnsupportedMethod));
            }
            (client.principal.clone(), client.reports_profile_status)
        };
        match request {
            Request::WorkbenchRead { .. } => self
                .read_workbench(&principal)
                .map(|result| Some(ResponseResult::Workbench(Box::new(result)))),
            Request::WorkbenchSave { params, .. } => self
                .save_workbench(&principal, params)
                .map(|result| Some(ResponseResult::Workbench(Box::new(result)))),
            Request::AgentInspect { params, .. } => {
                let (result, generation) = self.inspect_agent(params.profile_id).await?;
                let mut state = self.state();
                let client = state
                    .peers
                    .get_mut(peer)
                    .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
                client.inspected_profiles.insert(
                    result.profile_id.clone(),
                    (generation, result.models.clone()),
                );
                Ok(Some(ResponseResult::AgentInspect(result)))
            }
            Request::OperationGet { params, .. } => {
                let state = self.state();
                let record = state
                    .store
                    .get(&principal, &params.operation_id)
                    .map_err(storage_error)?
                    .ok_or_else(|| public_error(ErrorCode::NotFound))?;
                if record.expired() {
                    return Err(public_error(ErrorCode::OperationExpired));
                }
                Ok(Some(ResponseResult::Receipt(record.receipt)))
            }
            Request::SessionList { params, .. } => {
                let (mut result, failed) = self
                    .list(&principal, params, reports_profile_status)
                    .await?;
                for session in &mut result.sessions {
                    session.configured_model = None;
                }
                let state = self.state();
                if reports_profile_status {
                    let methods = state
                        .peers
                        .get(peer)
                        .and_then(|client| client.methods.as_deref())
                        .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
                    result.profile_status = Some(self.profile_status(&state, methods, &failed));
                }
                Ok(Some(ResponseResult::SessionList(result)))
            }
            Request::SessionHistory { params, .. } => self
                .history_page(params)
                .await
                .map(|page| Some(ResponseResult::History(page))),
            Request::SessionSubscribe {
                request_id, params, ..
            } => {
                if let Some(cursor) = params.cursor.as_ref() {
                    self.state()
                        .validate_cursor(peer, &params.session_id, cursor)?;
                }
                self.load(&params.session_id).await?;
                self.state().subscribe(
                    peer,
                    request_id,
                    &params.session_id,
                    params.cursor.as_ref(),
                )?;
                Ok(None)
            }
            Request::SessionUnsubscribe { params, .. } => {
                self.state().unsubscribe(peer, &params.subscription_id);
                Ok(Some(ResponseResult::Unsubscribe(
                    SessionUnsubscribeResult {
                        subscription_id: params.subscription_id,
                        closed: Closed,
                    },
                )))
            }
            request => self
                .write(peer, &principal, request)
                .await
                .map(|receipt| Some(ResponseResult::Receipt(receipt))),
        }
    }
}

impl Connection {
    pub async fn request(&self, request: Request) -> bool {
        let request_id = request.request_id().clone();
        let response = match self.runtime.route(&self.id, request).await {
            Ok(Some(result)) => success(request_id.clone(), result),
            Ok(None) => return self.runtime.state().peers.contains_key(&self.id),
            Err(error) => failure(request_id.clone(), error),
        };
        let response = if within_message_budget(&response) {
            response
        } else {
            failure(request_id, public_error(ErrorCode::ResourceExhausted))
        };
        self.runtime.state().deliver(&self.id, response)
    }

    pub fn revoke(&self) {
        self.runtime.state().peers.remove(&self.id);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Workspace {
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl Workspace {
    fn contains(&self, workspace: &Self) -> bool {
        self.verify().is_ok() && self.contains_verified(workspace)
    }

    fn contains_verified(&self, workspace: &Self) -> bool {
        workspace.path.starts_with(&self.path) && (workspace == self || workspace.verify().is_ok())
    }

    fn pin(path: &Path) -> Option<Self> {
        let path = path.canonicalize().ok()?;
        let metadata = fs::metadata(&path).ok()?;
        if !metadata.is_dir() {
            return None;
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            path,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
        })
    }

    fn verify(&self) -> Result<()> {
        let current = Self::pin(&self.path).ok_or_else(|| reason(ErrorReason::WorkspaceMissing))?;
        if &current == self {
            Ok(())
        } else {
            Err(reason(ErrorReason::WorkspaceChanged))
        }
    }

    fn identity(&self) -> String {
        #[cfg(unix)]
        return format!("{}:{}:{}", self.device, self.inode, self.path.display());
        #[cfg(not(unix))]
        self.path.display().to_string()
    }
}

fn capability(method: Method) -> Capability {
    match method {
        Method::WorkbenchRead => Capability::WorkbenchRead,
        Method::WorkbenchSave => Capability::WorkbenchSave,
        Method::AgentInspect => Capability::AgentInspect,
        Method::OperationGet => Capability::OperationGet,
        Method::SessionList => Capability::SessionList,
        Method::SessionHistory => Capability::SessionHistory,
        Method::SessionCreate => Capability::SessionCreate,
        Method::SessionSubscribe => Capability::SessionSubscribe,
        Method::SessionUnsubscribe => Capability::SessionUnsubscribe,
        Method::TurnStart => Capability::TurnStart,
        Method::TurnContinueAfterUnknown => Capability::TurnContinueAfterUnknown,
        Method::TurnStartImage => Capability::TurnStartImage,
        Method::TurnStop => Capability::TurnStop,
        Method::InteractionRespond => Capability::InteractionRespond,
    }
}

fn new_id() -> Id {
    Id::new(uuid::Uuid::new_v4().to_string()).expect("UUID is nonempty")
}

fn public_error(code: ErrorCode) -> WireError {
    WireError {
        code,
        message: None,
        details: None,
    }
}

fn reason(reason: ErrorReason) -> WireError {
    WireError {
        code: reason.category(),
        message: None,
        details: Some(ErrorDetails { reason }),
    }
}

fn storage_error(error: rusqlite::Error) -> WireError {
    public_error(match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DiskFull) => ErrorCode::ResourceExhausted,
        _ => ErrorCode::InternalError,
    })
}

fn failure(request_id: Id, error: WireError) -> Message {
    Message::Response(Response::Error(ErrorResponse {
        kind: ResponseKind::Response,
        request_id,
        error,
    }))
}

#[cfg(all(test, unix))]
mod adapter_conformance;
#[cfg(all(test, unix))]
mod lifecycle_tests;
#[cfg(all(test, unix))]
mod profile_status_tests;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use omuvo_agent_core::Profile;

    #[test]
    fn profile_can_send_in_a_loaded_session_without_resumption_support() {
        let profile = Profile {
            id: new_id(),
            agent_kind: "fixture",
            label: "Fixture",
            actions: &[Action::CreateSession, Action::StartTurn],
        };

        assert!(agents::profile_supports_method(
            &profile,
            Method::SessionCreate
        ));
        assert!(agents::profile_supports_method(&profile, Method::TurnStart));
        assert!(!agents::profile_supports_method(
            &profile,
            Method::SessionSubscribe
        ));
        assert!(!profile.supports(Action::ResumeSession));
    }

    #[test]
    fn workspace_replacement_fails_the_original_binding() {
        let root = std::env::temp_dir().join(format!("omuvo-workspace-{}", new_id().as_str()));
        let path = root.join("workspace");
        fs::create_dir_all(&path).unwrap();
        let bound = Workspace::pin(&path).unwrap();
        fs::rename(&path, root.join("former-workspace")).unwrap();
        assert_eq!(
            bound.verify().unwrap_err().details.unwrap().reason,
            ErrorReason::WorkspaceMissing
        );
        fs::create_dir(&path).unwrap();
        assert_eq!(
            bound.verify().unwrap_err().details.unwrap().reason,
            ErrorReason::WorkspaceChanged
        );
        fs::remove_dir_all(root).unwrap();
    }
}
