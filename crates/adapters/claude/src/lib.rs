mod history;
mod stream;

#[cfg(all(test, unix))]
mod tests;

use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use omuvo_agent_core::{
    Action, Event, NativeError as Error, NativeHistory, NativeSession, NativeSessionPage, Profile,
    StartOutcome, TurnIdentity,
};
use omuvo_protocol::{Earlier, Id, TurnStatus};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const MAX_ACTIVE: usize = 8;
const MAX_RESERVED: usize = 128;

pub fn default_profile() -> Profile {
    Profile {
        id: Id::new("claude").expect("valid profile ID"),
        agent_kind: "claude",
        label: "Claude Code",
        actions: &[
            Action::ListHistory,
            Action::ReadHistory,
            Action::CreateSession,
            Action::ResumeSession,
            Action::StartTurn,
            Action::StopTurn,
        ],
    }
}

#[derive(Clone)]
pub struct ClaudeAdapter(Arc<Inner>);

struct Inner {
    executable: PathBuf,
    history: history::Directory,
    events: mpsc::Sender<Event>,
    sessions: Mutex<Sessions>,
}

#[derive(Default)]
struct Sessions {
    reserved: HashMap<Uuid, PathBuf>,
    active: HashMap<Uuid, Active>,
}

struct Active {
    turn: Uuid,
    cancel: Option<oneshot::Sender<()>>,
}

impl ClaudeAdapter {
    pub async fn open(
        executable: &Path,
        workspace: &Path,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let config = env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".claude")))
            .filter(|path| path.is_absolute())
            .ok_or(Error::Unavailable)?;
        Self::open_with_config(executable, workspace, config).await
    }

    async fn open_with_config(
        executable: &Path,
        workspace: &Path,
        config: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let executable = if executable.components().count() > 1 {
            executable.canonicalize().map_err(|_| Error::Unavailable)?
        } else {
            executable.to_path_buf()
        };
        let directory = history::Directory::new(&config, workspace)?;
        stream::probe(&executable, &directory.workspace).await?;
        let (events, receiver) = mpsc::channel(64);
        Ok((
            Self(Arc::new(Inner {
                executable,
                history: directory,
                events,
                sessions: Mutex::default(),
            })),
            receiver,
        ))
    }

    pub async fn list(
        &self,
        archived: bool,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<NativeSessionPage, Error> {
        let directory = self.0.history.clone();
        let cursor = cursor.map(SessionCursor::parse).transpose()?;
        tokio::task::spawn_blocking(move || directory.list(archived, cursor, limit))
            .await
            .map_err(|_| Error::Unavailable)?
    }

    pub async fn read(&self, id: &str) -> Result<NativeHistory, Error> {
        let session = parse_id(id)?;
        let reserved = self
            .0
            .sessions
            .lock()
            .map_err(|_| Error::Unavailable)?
            .reserved
            .get(&session)
            .cloned();
        let directory = self.0.history.clone();
        tokio::task::spawn_blocking(move || match directory.read(session) {
            Err(Error::Missing) if reserved.is_some() => Ok(NativeHistory {
                session: fresh(session, reserved.ok_or(Error::Missing)?),
                turns: Vec::new(),
                earlier: Earlier::None,
            }),
            result => result,
        })
        .await
        .map_err(|_| Error::Unavailable)?
    }

    pub async fn create(&self, cwd: &Path) -> Result<Option<NativeSession>, Error> {
        let cwd = self.0.history.workspace_path(cwd)?;
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        if state.reserved.len() >= MAX_RESERVED {
            return Err(Error::Busy);
        }
        let id = Uuid::new_v4();
        state.reserved.insert(id, cwd.clone());
        Ok(Some(fresh(id, cwd)))
    }

    pub async fn resume(&self, id: &str, cwd: &Path) -> Result<Option<NativeSession>, Error> {
        let session = parse_id(id)?;
        let cwd = self.0.history.workspace_path(cwd)?;
        let directory = self.0.history.clone();
        let existing = tokio::task::spawn_blocking(move || directory.locate(session))
            .await
            .map_err(|_| Error::Unavailable)?;
        if let Ok(record) = existing {
            return (record.session.directory.as_deref() == Some(&cwd))
                .then_some(Some(record.session))
                .ok_or(Error::InvalidRequest);
        }
        if !matches!(existing, Err(Error::Missing)) {
            return Err(Error::Unavailable);
        }
        let state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        (state.reserved.get(&session) == Some(&cwd))
            .then(|| Some(fresh(session, cwd)))
            .ok_or(Error::Missing)
    }

    pub async fn start_turn(
        &self,
        id: &str,
        turn_id: &Id,
        text: &str,
        expected_cwd: &Path,
    ) -> Result<StartOutcome, Error> {
        let session = parse_id(id)?;
        let turn = parse_id(turn_id.as_str())?;
        if text.trim().is_empty() || text.len() > 256 * 1024 {
            return Err(Error::InvalidRequest);
        }
        let directory = self.0.history.clone();
        let existing = tokio::task::spawn_blocking(move || directory.locate(session))
            .await
            .map_err(|_| Error::Unavailable)?;
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        if state.active.contains_key(&session) || state.active.len() >= MAX_ACTIVE {
            return Err(Error::Busy);
        }
        let (cwd, resumed) = match existing {
            Ok(record) => (record.session.directory.ok_or(Error::InvalidRequest)?, true),
            Err(Error::Missing) => (
                state
                    .reserved
                    .get(&session)
                    .cloned()
                    .ok_or(Error::Missing)?,
                false,
            ),
            Err(error) => return Err(error),
        };
        let cwd = self.0.history.workspace_path(&cwd)?;
        if cwd != expected_cwd {
            return Err(Error::InvalidRequest);
        }
        let child = stream::launch(
            &self.0.executable,
            &cwd,
            &self.0.history.config,
            session,
            resumed,
        )?;
        let (cancel, cancelled) = oneshot::channel();
        state.active.insert(
            session,
            Active {
                turn,
                cancel: Some(cancel),
            },
        );
        let events = self.0.events.clone();
        let adapter = Arc::downgrade(&self.0);
        let text = text.to_owned();
        let identity = turn_identity(turn);
        let dispatched = identity.clone();
        tokio::spawn(async move {
            let (status, confirmed) =
                stream::drive(child, &text, session, turn, &events, cancelled).await;
            if let Some(adapter) = adapter.upgrade()
                && let Ok(mut state) = adapter.sessions.lock()
            {
                if confirmed || status == TurnStatus::Unknown {
                    state.reserved.remove(&session);
                }
                state.active.remove(&session);
            }
            let event = if confirmed {
                Event::Finished {
                    session_id: session.to_string(),
                    turn: identity,
                    status,
                }
            } else {
                Event::Unconfirmed {
                    session_id: session.to_string(),
                    turn: identity,
                    status,
                }
            };
            let _ = events.send(event).await;
        });
        Ok(StartOutcome::Dispatched { turn: dispatched })
    }

    pub async fn interrupt(&self, id: &str, turn_id: &str) -> Result<(), Error> {
        let session = parse_id(id)?;
        let turn = parse_id(turn_id)?;
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        let active = state
            .active
            .get_mut(&session)
            .filter(|active| active.turn == turn)
            .ok_or(Error::Missing)?;
        if let Some(cancel) = active.cancel.take() {
            cancel.send(()).map_err(|_| Error::OutcomeUnknown)?;
        }
        Ok(())
    }

    pub async fn release(&self, id: &str) -> Result<bool, Error> {
        let session = parse_id(id)?;
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        if state.active.contains_key(&session) {
            return Ok(false);
        }
        state.reserved.remove(&session);
        Ok(true)
    }

    pub async fn is_loaded(&self, id: &str) -> Result<bool, Error> {
        let session = parse_id(id)?;
        Ok(self
            .0
            .sessions
            .lock()
            .map_err(|_| Error::Unavailable)?
            .active
            .contains_key(&session))
    }
}

fn turn_identity(turn: Uuid) -> TurnIdentity {
    let native_id = turn.to_string();
    let public_hint = Id::new(native_id.as_str()).expect("UUID is a valid ID");
    TurnIdentity {
        native_id,
        public_hint: Some(public_hint),
    }
}

fn fresh(id: Uuid, cwd: PathBuf) -> NativeSession {
    NativeSession {
        id: id.to_string(),
        directory: Some(cwd),
        title: None,
        created_at: None,
        updated_at: None,
    }
}

fn parse_id(id: &str) -> Result<Uuid, Error> {
    Uuid::parse_str(id)
        .ok()
        .filter(|parsed| parsed.to_string() == id)
        .ok_or(Error::InvalidRequest)
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct SessionCursor {
    modified: u64,
    id: Uuid,
}

impl SessionCursor {
    fn parse(value: &str) -> Result<Self, Error> {
        let (modified, id) = value.split_once(':').ok_or(Error::InvalidRequest)?;
        Ok(Self {
            modified: modified.parse().map_err(|_| Error::InvalidRequest)?,
            id: parse_id(id)?,
        })
    }

    fn encode(self) -> String {
        format!("{}:{}", self.modified, self.id)
    }
}
