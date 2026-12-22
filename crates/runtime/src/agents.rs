use std::path::Path;

use omuvo_agent_core::{NativeSession, NativeSessionPage, NativeTurn, Profile};
use omuvo_claude_adapter::{ClaudeAdapter, Error as ClaudeError, History as ClaudeHistory};
use omuvo_codex_adapter::{CodexAdapter, Error as CodexError};
use omuvo_protocol::{ErrorCode, ErrorReason, WireError};
use serde_json::Value;

use crate::{public_error, reason};

pub(crate) const CODEX: &str = "codex";
pub(crate) const CLAUDE: &str = "claude";

pub(crate) struct Agent {
    pub profile: Profile,
    pub backend: Backend,
}

pub(crate) enum Backend {
    Codex(CodexAdapter),
    Claude(ClaudeAdapter),
}

pub(crate) enum History {
    Codex(Value),
    Claude(ClaudeHistory),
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

impl From<CodexError> for Error {
    fn from(error: CodexError) -> Self {
        if error == CodexError::OutcomeUnknown {
            Self::OutcomeUnknown
        } else {
            Self::Failed(crate::native::native_error(error))
        }
    }
}

impl From<ClaudeError> for Error {
    fn from(error: ClaudeError) -> Self {
        Self::Failed(match error {
            ClaudeError::OutcomeUnknown => return Self::OutcomeUnknown,
            ClaudeError::Missing => reason(ErrorReason::SessionMissing),
            ClaudeError::Busy => reason(ErrorReason::SessionBusy),
            ClaudeError::InvalidRequest => public_error(ErrorCode::InvalidRequest),
            ClaudeError::Unavailable | ClaudeError::NativeRejected => {
                reason(ErrorReason::AgentUnavailable)
            }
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
        })
    }

    pub async fn read(&self, id: &str) -> Result<History, Error> {
        Ok(match self {
            Self::Codex(adapter) => {
                let value = match adapter.read(id, true).await {
                    Err(CodexError::NativeRejected { .. }) => adapter.read(id, false).await?,
                    result => result?,
                };
                History::Codex(value)
            }
            Self::Claude(adapter) => History::Claude(adapter.read(id).await?),
        })
    }

    pub async fn create(&self, path: &Path) -> Result<Option<NativeSession>, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.create(path).await?,
            Self::Claude(adapter) => Some(adapter.create(path).await?),
        })
    }

    pub async fn resume(&self, id: &str, path: &Path) -> Result<Option<NativeSession>, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.resume(id, path).await?,
            Self::Claude(adapter) => Some(adapter.resume(id, path).await?),
        })
    }

    pub async fn start_turn(
        &self,
        id: &str,
        turn: &str,
        text: &str,
        expected_cwd: &Path,
    ) -> Result<Option<NativeTurn>, Error> {
        Ok(match self {
            Self::Codex(adapter) => adapter.start_turn(id, text).await?,
            Self::Claude(adapter) => Some(adapter.start_turn(id, turn, text, expected_cwd).await?),
        })
    }

    pub async fn interrupt(&self, id: &str, turn: &str) -> Result<(), Error> {
        match self {
            Self::Codex(adapter) => adapter.interrupt(id, turn).await.map_err(Into::into),
            Self::Claude(adapter) => adapter.interrupt(id, turn).await.map_err(Into::into),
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
        }
    }
}
