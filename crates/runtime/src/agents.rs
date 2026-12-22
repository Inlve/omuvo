use std::path::Path;

use omuvo_agent_core::{
    InteractionHandle, InteractionResponse, NativeError, NativeHistory, NativeSession,
    NativeSessionPage, Profile, StartOutcome,
};
use omuvo_claude_adapter::ClaudeAdapter;
use omuvo_codex_adapter::CodexAdapter;
use omuvo_pi_adapter::PiAdapter;
use omuvo_protocol::{ErrorCode, ErrorReason, Id, WireError};

use crate::{public_error, reason};

pub(crate) const LEGACY_PROFILE: &str = "codex";

pub(crate) struct Agent {
    pub profile: Profile,
    pub backend: Backend,
}

pub(crate) enum Backend {
    Codex(CodexAdapter),
    Claude(ClaudeAdapter),
    Pi(PiAdapter),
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
        text: &str,
        expected_cwd: &Path,
    ) -> Result<StartOutcome, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.start_turn(id, turn, text, expected_cwd).await?,
            Self::Claude(adapter) => adapter.start_turn(id, turn, text, expected_cwd).await?,
            Self::Pi(adapter) => adapter.start_turn(id, turn, text, expected_cwd).await?,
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
