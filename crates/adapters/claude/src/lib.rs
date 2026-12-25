mod controls;
mod history;
mod stream;

#[cfg(all(test, unix))]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use omuvo_agent_core::{
    Action, AdapterCapabilities, Event, InteractionHandle, InteractionResponse,
    NativeError as Error, NativeHistory, NativeSession, NativeSessionPage, Profile,
    SESSION_MAX_ACTIVE, SESSION_MAX_PROCESSES, SESSION_MAX_RESERVED, SESSION_MAX_TURNS_PER_PROCESS,
    StartOutcome, TurnIdentity, TurnTimeouts,
};
use omuvo_protocol::{Earlier, Id, ToolPolicy, TurnStatus};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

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
            Action::ContinueAfterUnknown,
            Action::StopTurn,
        ],
    }
}

#[derive(Clone)]
pub struct ClaudeAdapter(Arc<Inner>);

impl AdapterCapabilities for ClaudeAdapter {
    fn tool_policy(&self) -> ToolPolicy {
        if self.0.controls.is_some() {
            ToolPolicy::AskRead
        } else {
            ToolPolicy::Disabled
        }
    }
}

struct Inner {
    executable: PathBuf,
    history: history::Directory,
    controls: Option<Arc<controls::Controls>>,
    timeouts: TurnTimeouts,
    events: mpsc::Sender<Event>,
    sessions: Mutex<Sessions>,
}

#[derive(Default)]
struct Sessions {
    reserved: HashMap<Uuid, PathBuf>,
    processes: HashMap<Uuid, Process>,
}

struct Process {
    cwd: PathBuf,
    turns: mpsc::Sender<stream::Turn>,
    shutdown: Option<oneshot::Sender<()>>,
    closed: watch::Receiver<bool>,
    active: Option<Active>,
    dispatched: HashSet<Uuid>,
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
        Self::open_configured(
            executable,
            workspace,
            config,
            true,
            TurnTimeouts::from_environment()?,
        )
        .await
    }

    #[cfg(all(test, unix))]
    async fn open_with_config(
        executable: &Path,
        workspace: &Path,
        config: PathBuf,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        Self::open_configured(
            executable,
            workspace,
            config,
            false,
            TurnTimeouts::default(),
        )
        .await
    }

    async fn open_configured(
        executable: &Path,
        workspace: &Path,
        config: PathBuf,
        use_host_controls: bool,
        timeouts: TurnTimeouts,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let executable = if executable.components().count() > 1 {
            executable.canonicalize().map_err(|_| Error::Unavailable)?
        } else {
            executable.to_path_buf()
        };
        let directory = history::Directory::new(&config, workspace)?;
        let controls = if use_host_controls {
            controls::Controls::from_environment(&directory.workspace)?
        } else {
            None
        };
        stream::probe(&executable, &directory.workspace, controls.is_some()).await?;
        let (events, receiver) = mpsc::channel(64);
        Ok((
            Self(Arc::new(Inner {
                executable,
                history: directory,
                controls,
                timeouts,
                events,
                sessions: Mutex::default(),
            })),
            receiver,
        ))
    }

    pub fn profile(&self) -> Profile {
        let mut profile = default_profile();
        if self.0.controls.is_some() {
            profile.actions = &[
                Action::ListHistory,
                Action::ReadHistory,
                Action::CreateSession,
                Action::ResumeSession,
                Action::StartTurn,
                Action::StopTurn,
                Action::Respond,
            ];
        }
        profile
    }

    pub fn respond(
        &self,
        handle: &InteractionHandle,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        self.0
            .controls
            .as_ref()
            .ok_or(Error::Unsupported)?
            .respond(handle, response)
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
        if state.reserved.len() >= SESSION_MAX_RESERVED {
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
        if state
            .processes
            .values()
            .filter(|process| process.active.is_some())
            .count()
            >= SESSION_MAX_ACTIVE
        {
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
        if !state.processes.contains_key(&session) {
            if state.processes.len() >= SESSION_MAX_PROCESSES {
                return Err(Error::Busy);
            }
            let process = self.launch_process(session, cwd.clone(), resumed)?;
            state.processes.insert(session, process);
        }
        let process = state
            .processes
            .get_mut(&session)
            .ok_or(Error::Unavailable)?;
        if process.cwd != cwd || process.dispatched.contains(&turn) {
            return Err(Error::InvalidRequest);
        }
        if process.active.is_some() || process.shutdown.is_none() {
            return Err(Error::Busy);
        }
        let (cancel, cancelled) = oneshot::channel();
        process
            .turns
            .try_send(stream::Turn {
                id: turn,
                text: text.into(),
                cancelled,
            })
            .map_err(|_| Error::Unavailable)?;
        process.dispatched.insert(turn);
        process.active = Some(Active {
            turn,
            cancel: Some(cancel),
        });
        Ok(StartOutcome::Dispatched {
            turn: turn_identity(turn),
        })
    }

    fn launch_process(&self, session: Uuid, cwd: PathBuf, resumed: bool) -> Result<Process, Error> {
        let mut connection = stream::launch(
            &self.0.executable,
            &cwd,
            &self.0.history.config,
            session,
            resumed,
            self.0.controls.clone(),
        )?;
        let max_turns = if self.0.controls.is_some() {
            1
        } else {
            SESSION_MAX_TURNS_PER_PROCESS
        };
        let (turns, mut queue) = mpsc::channel(1);
        let (shutdown, mut stopped) = oneshot::channel();
        let (closed, observed) = watch::channel(false);
        let events = self.0.events.clone();
        let adapter = Arc::downgrade(&self.0);
        let timeouts = self.0.timeouts;
        tokio::spawn(async move {
            let mut final_turn = None;
            let mut graceful = true;
            for index in 0..max_turns {
                let Some(turn) = connection
                    .next_turn(&mut queue, &mut stopped, &events)
                    .await
                else {
                    break;
                };
                let id = turn.id;
                let (status, confirmed) = connection.drive(session, turn, &events, timeouts).await;
                if status != TurnStatus::Completed || index + 1 == max_turns {
                    graceful = status == TurnStatus::Completed;
                    final_turn = Some((id, status, confirmed));
                    break;
                }
                if let Some(adapter) = adapter.upgrade()
                    && let Ok(mut state) = adapter.sessions.lock()
                {
                    state.reserved.remove(&session);
                    if let Some(process) = state.processes.get_mut(&session) {
                        process.active = None;
                    }
                }
                if events
                    .send(terminal_event(session, id, status, confirmed))
                    .await
                    .is_err()
                {
                    graceful = false;
                    break;
                }
            }
            queue.close();
            let unreaped = connection.close(graceful).await;
            let reaped = unreaped.is_none();
            let terminal = final_turn.or_else(|| {
                queue
                    .try_recv()
                    .ok()
                    .map(|turn| (turn.id, TurnStatus::Unknown, false))
            });
            if let Some(adapter) = adapter.upgrade()
                && let Ok(mut state) = adapter.sessions.lock()
            {
                if terminal.is_some_and(|(_, status, confirmed)| {
                    confirmed || status == TurnStatus::Unknown
                }) {
                    state.reserved.remove(&session);
                }
                if reaped {
                    state.processes.remove(&session);
                } else if let Some(process) = state.processes.get_mut(&session) {
                    process.active = None;
                    process.shutdown = None;
                }
            }
            if let Some(child) = unreaped {
                reap_in_background(adapter, session, child, closed);
            } else {
                closed.send_replace(true);
                drop(closed);
            }
            if let Some((id, status, confirmed)) = terminal {
                let _ = events
                    .send(terminal_event(session, id, status, confirmed))
                    .await;
            }
        });
        Ok(Process {
            cwd,
            turns,
            shutdown: Some(shutdown),
            closed: observed,
            active: None,
            dispatched: HashSet::new(),
        })
    }

    pub async fn interrupt(&self, id: &str, turn_id: &str) -> Result<(), Error> {
        let session = parse_id(id)?;
        let turn = parse_id(turn_id)?;
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        let active = state
            .processes
            .get_mut(&session)
            .and_then(|process| process.active.as_mut())
            .filter(|active| active.turn == turn)
            .ok_or(Error::Missing)?;
        if let Some(cancel) = active.cancel.take() {
            cancel.send(()).map_err(|_| Error::OutcomeUnknown)?;
        }
        Ok(())
    }

    pub async fn release(&self, id: &str) -> Result<bool, Error> {
        let session = parse_id(id)?;
        let mut closed = {
            let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
            let Some(process) = state.processes.get_mut(&session) else {
                state.reserved.remove(&session);
                return Ok(true);
            };
            if process.active.is_some() {
                return Ok(false);
            }
            if let Some(shutdown) = process.shutdown.take() {
                let _ = shutdown.send(());
            }
            let closed = process.closed.clone();
            state.reserved.remove(&session);
            closed
        };
        Ok(closed.wait_for(|reaped| *reaped).await.is_ok())
    }

    pub async fn is_loaded(&self, id: &str) -> Result<bool, Error> {
        let session = parse_id(id)?;
        Ok(self
            .0
            .sessions
            .lock()
            .map_err(|_| Error::Unavailable)?
            .processes
            .contains_key(&session))
    }
}

fn reap_in_background(
    adapter: std::sync::Weak<Inner>,
    session: Uuid,
    mut child: tokio::process::Child,
    closed: watch::Sender<bool>,
) {
    tokio::spawn(async move {
        let _ = child.kill().await;
        let _ = child.wait().await;
        if let Some(adapter) = adapter.upgrade()
            && let Ok(mut state) = adapter.sessions.lock()
        {
            state.processes.remove(&session);
        }
        closed.send_replace(true);
    });
}

fn terminal_event(session: Uuid, turn: Uuid, status: TurnStatus, confirmed: bool) -> Event {
    let session_id = session.to_string();
    let turn = turn_identity(turn);
    if confirmed {
        Event::Finished {
            session_id,
            turn,
            status,
        }
    } else {
        Event::Unconfirmed {
            session_id,
            turn,
            status,
        }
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
        model: None,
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

#[cfg(all(test, unix))]
mod reap_tests {
    use super::*;
    use tokio::process::Command;

    #[tokio::test]
    async fn reap_in_background_kills_child_removes_slot_and_marks_closed() {
        let root = std::env::temp_dir().join(format!("omuvo-claude-reap-{}", Uuid::new_v4()));
        let workspace = root.join("workspace");
        let config = root.join("config");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let directory = history::Directory::new(&config, &workspace).unwrap();
        let (events, _rx) = mpsc::channel(4);
        let adapter = ClaudeAdapter(Arc::new(Inner {
            executable: PathBuf::from("claude"),
            history: directory,
            controls: None,
            timeouts: TurnTimeouts::default(),
            events,
            sessions: Mutex::default(),
        }));
        let session = Uuid::new_v4();
        let (turns, _turns_rx) = mpsc::channel(1);
        let (closed_tx, closed_rx) = watch::channel(false);
        {
            let mut state = adapter.0.sessions.lock().unwrap();
            state.reserved.insert(session, workspace.clone());
            state.processes.insert(
                session,
                Process {
                    cwd: workspace.clone(),
                    turns,
                    shutdown: None,
                    closed: closed_rx.clone(),
                    active: None,
                    dispatched: HashSet::new(),
                },
            );
        }
        assert!(adapter.is_loaded(&session.to_string()).await.unwrap());
        let turn_id = Id::new(Uuid::new_v4().to_string()).unwrap();
        assert_eq!(
            adapter
                .start_turn(&session.to_string(), &turn_id, "hello", &workspace)
                .await
                .unwrap_err(),
            Error::Busy
        );
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        reap_in_background(Arc::downgrade(&adapter.0), session, child, closed_tx);
        let mut rx = closed_rx;
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.wait_for(|v| *v))
            .await
            .unwrap()
            .unwrap();
        assert!(!adapter.is_loaded(&session.to_string()).await.unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }
}
