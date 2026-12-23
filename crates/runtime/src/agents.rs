use std::{path::Path, sync::Mutex};

use omuvo_agent_core::{
    Action, Event, InteractionHandle, InteractionResponse, NativeError, NativeHistory,
    NativeSession, NativeSessionPage, Profile, StartOutcome, TurnInput,
};
use omuvo_claude_adapter::ClaudeAdapter;
use omuvo_codex_adapter::CodexAdapter;
use omuvo_pi_adapter::PiAdapter;
use omuvo_protocol::{
    AgentInspectResult, CatalogStatus, ErrorCode, ErrorReason, Id, Method, ToolPolicy, WireError,
};
use tokio::sync::mpsc;

use crate::{public_error, reason};

pub(crate) const LEGACY_PROFILE: &str = "codex";

pub(crate) struct Agent {
    pub profile: Profile,
    slot: Mutex<Slot>,
}

struct Slot {
    generation: u64,
    backend: Option<Backend>,
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub generation: u64,
    pub backend: Backend,
}

pub(crate) enum Restart {
    Codex(std::path::PathBuf),
}

impl Restart {
    pub async fn open(&self) -> Result<(Backend, mpsc::Receiver<Event>), NativeError> {
        match self {
            Self::Codex(executable) => {
                let (adapter, events) = CodexAdapter::spawn(executable).await?;
                Ok((Backend::Codex(adapter), events))
            }
        }
    }
}

#[derive(Clone)]
pub(crate) enum Backend {
    Codex(CodexAdapter),
    Claude(ClaudeAdapter),
    Pi(PiAdapter),
}

impl Agent {
    pub fn new(profile: Profile, backend: Backend) -> Self {
        Self {
            profile,
            slot: Mutex::new(Slot {
                generation: 1,
                backend: Some(backend),
            }),
        }
    }

    pub fn health(&self) -> crate::ProfileHealth {
        let slot = self
            .slot
            .lock()
            .expect("profile slot mutex is not poisoned");
        crate::ProfileHealth {
            generation: slot.generation,
            available: slot.backend.is_some(),
        }
    }

    pub fn supports(&self, action: Action) -> bool {
        self.profile.supports(action)
            && (action != Action::StartImage
                || matches!(
                    self.slot.lock().expect("profile slot mutex is not poisoned").backend.as_ref(),
                    Some(Backend::Codex(adapter)) if adapter.supports_images()
                ))
    }

    pub fn supports_method(&self, method: Method) -> bool {
        profile_supports_method(&self.profile, method)
            && (method != Method::TurnStartImage || self.supports(Action::StartImage))
    }

    pub fn binding(&self) -> crate::state::Result<Binding> {
        let slot = self
            .slot
            .lock()
            .expect("profile slot mutex is not poisoned");
        Ok(Binding {
            generation: slot.generation,
            backend: slot
                .backend
                .clone()
                .ok_or_else(|| reason(ErrorReason::AgentUnavailable))?,
        })
    }

    pub fn is_current(&self, generation: u64) -> bool {
        let health = self.health();
        health.available && health.generation == generation
    }

    pub fn retire(&self, generation: u64) -> bool {
        let mut slot = self
            .slot
            .lock()
            .expect("profile slot mutex is not poisoned");
        slot.generation == generation && slot.backend.take().is_some()
    }

    pub fn replace(&self, backend: Backend) -> u64 {
        let mut slot = self
            .slot
            .lock()
            .expect("profile slot mutex is not poisoned");
        slot.generation += 1;
        slot.backend = Some(backend);
        slot.generation
    }
}

pub(crate) fn profile_supports_method(profile: &Profile, method: Method) -> bool {
    let action = match method {
        Method::AgentInspect => Action::StartTurn,
        Method::SessionList => Action::ListHistory,
        Method::SessionSubscribe | Method::SessionHistory => Action::ReadHistory,
        Method::SessionCreate => Action::CreateSession,
        Method::TurnStart => Action::StartTurn,
        Method::TurnStartImage => Action::StartImage,
        Method::TurnStop => Action::StopTurn,
        Method::InteractionRespond => Action::Respond,
        Method::OperationGet | Method::SessionUnsubscribe => return true,
    };
    profile.supports(action)
}

pub(crate) enum Error {
    Failed(WireError),
    OutcomeUnknown,
}

impl Error {
    pub fn wire(self) -> WireError {
        match self {
            Self::Failed(error) => error,
            Self::OutcomeUnknown => reason(ErrorReason::AgentUnavailable),
        }
    }
}

impl From<NativeError> for Error {
    fn from(error: NativeError) -> Self {
        Self::Failed(match error {
            NativeError::OutcomeUnknown => return Self::OutcomeUnknown,
            NativeError::Unavailable => reason(ErrorReason::AgentUnavailable),
            NativeError::Unsupported => reason(ErrorReason::AgentCapabilityUnavailable),
            NativeError::Capacity => public_error(ErrorCode::ResourceExhausted),
            NativeError::Busy => reason(ErrorReason::SessionBusy),
            NativeError::Missing => reason(ErrorReason::SessionMissing),
            NativeError::InvalidRequest => public_error(ErrorCode::InvalidRequest),
        })
    }
}

impl Backend {
    pub async fn validate_options(&self, input: &TurnInput) -> Result<(), Error> {
        if input.model.is_none() {
            return Ok(());
        }
        let Self::Codex(adapter) = self else {
            return Err(NativeError::Unsupported.into());
        };
        let (status, models) = adapter.models().await;
        if status == CatalogStatus::Unavailable {
            return Err(NativeError::Unavailable.into());
        }
        if !models.iter().any(|option| input.matches_model(option)) {
            return Err(NativeError::Unsupported.into());
        }
        Ok(())
    }

    pub async fn list(
        &self,
        archived: bool,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<NativeSessionPage, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.list(archived, cursor, limit).await?,
            Self::Claude(adapter) => adapter.list(archived, cursor, limit).await?,
            Self::Pi(adapter) => adapter.list(archived, cursor, limit).await?,
        })
    }

    pub async fn read(&self, id: &str) -> Result<NativeHistory, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.read(id).await?,
            Self::Claude(adapter) => adapter.read(id).await?,
            Self::Pi(adapter) => adapter.read(id).await?,
        })
    }

    pub async fn read_for_paging(&self, id: &str) -> Result<NativeHistory, Error> {
        match self {
            Self::Codex(adapter) => adapter.read_for_paging(id).await.map_err(Into::into),
            _ => self.read(id).await,
        }
    }

    pub async fn create(&self, path: &Path) -> Result<Option<NativeSession>, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.create(path).await?,
            Self::Claude(adapter) => adapter.create(path).await?,
            Self::Pi(adapter) => adapter.create(path).await?,
        })
    }

    pub async fn resume(&self, id: &str, path: &Path) -> Result<Option<NativeSession>, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.resume(id, path).await?,
            Self::Claude(adapter) => adapter.resume(id, path).await?,
            Self::Pi(adapter) => adapter.resume(id, path).await?,
        })
    }

    pub async fn start_turn(
        &self,
        id: &str,
        turn: &Id,
        input: &TurnInput,
        expected_cwd: &Path,
    ) -> Result<StartOutcome, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.start_turn(id, turn, input).await?,
            _ if input.png_base64.is_some() => return Err(NativeError::Unsupported.into()),
            Self::Claude(adapter) => {
                adapter
                    .start_turn(id, turn, &input.text, expected_cwd)
                    .await?
            }
            Self::Pi(adapter) => {
                adapter
                    .start_turn(id, turn, &input.text, expected_cwd)
                    .await?
            }
        })
    }

    pub async fn interrupt(&self, id: &str, turn: &str) -> Result<(), Error> {
        match self {
            Self::Codex(adapter) => adapter.interrupt(id, turn).await.map_err(Into::into),
            Self::Claude(adapter) => adapter.interrupt(id, turn).await.map_err(Into::into),
            Self::Pi(adapter) => adapter.interrupt(id, turn).await.map_err(Into::into),
        }
    }

    pub async fn respond(
        &self,
        handle: &InteractionHandle,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        match self {
            Self::Codex(adapter) => adapter.respond(handle, response).await.map_err(Into::into),
            Self::Claude(adapter) => adapter.respond(handle, response).map_err(Into::into),
            Self::Pi(_) => Err(NativeError::Unsupported.into()),
        }
    }

    pub async fn released(&self, id: &str, unsubscribe: bool) -> bool {
        match self {
            Self::Codex(adapter) => {
                (unsubscribe && adapter.release(id).await == Ok(true))
                    || adapter.is_loaded(id).await == Ok(false)
            }
            Self::Claude(adapter) => {
                (unsubscribe && adapter.release(id).await == Ok(true))
                    || adapter.is_loaded(id).await == Ok(false)
            }
            Self::Pi(adapter) => {
                (unsubscribe && adapter.release(id).await == Ok(true))
                    || adapter.is_loaded(id).await == Ok(false)
            }
        }
    }
}

impl crate::Runtime {
    pub(crate) async fn inspect_agent(
        &self,
        profile_id: Id,
    ) -> crate::state::Result<(AgentInspectResult, u64)> {
        let agent = self.require_action(Some(&profile_id), Action::StartTurn)?;
        let binding = agent.binding()?;
        let (policy, model_status, models) = match &binding.backend {
            Backend::Codex(adapter) => {
                let (status, models) = adapter.models().await;
                (ToolPolicy::ReadOnly, status, models)
            }
            Backend::Claude(_) if agent.profile.supports(Action::Respond) => {
                (ToolPolicy::AskRead, CatalogStatus::Unsupported, Vec::new())
            }
            _ => (ToolPolicy::Disabled, CatalogStatus::Unsupported, Vec::new()),
        };
        if !agent.is_current(binding.generation) {
            return Err(reason(ErrorReason::AgentUnavailable));
        }
        Ok((
            AgentInspectResult {
                profile_id,
                tools: policy != ToolPolicy::Disabled,
                policy,
                mcp: false,
                skills: false,
                commands: Vec::new(),
                models,
                model_status,
            },
            binding.generation,
        ))
    }
}
