mod history;
mod rpc;

#[cfg(all(test, unix))]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use omuvo_agent_core::{
    Action, AdapterCapabilities, Event, NativeError as Error, NativeHistory, NativeSession,
    NativeSessionPage, Profile, SESSION_IDLE_TIMEOUT, SESSION_MAX_ACTIVE, SESSION_MAX_PROCESSES,
    SESSION_MAX_RESERVED, SESSION_MAX_TURNS_PER_PROCESS, StartOutcome, TurnIdentity, TurnTimeouts,
};
use omuvo_protocol::{Earlier, Id, TurnStatus};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

pub fn default_profile() -> Profile {
    Profile {
        id: Id::new("pi").expect("valid profile ID"),
        agent_kind: "pi",
        label: "Pi",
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
pub struct PiAdapter(Arc<Inner>);

impl AdapterCapabilities for PiAdapter {}

struct Inner {
    executable: PathBuf,
    history: history::Directory,
    events: mpsc::Sender<Event>,
    timeouts: TurnTimeouts,
    sessions: Mutex<Sessions>,
}

#[derive(Default)]
struct Sessions {
    reserved: HashMap<Uuid, PathBuf>,
    processes: HashMap<Uuid, Process>,
}

struct Process {
    cwd: PathBuf,
    turns: mpsc::Sender<Prompt>,
    shutdown: Option<oneshot::Sender<()>>,
    closed: watch::Receiver<bool>,
    active: Option<Active>,
    dispatched: HashSet<Id>,
}

struct Prompt {
    turn: Id,
    path: Option<PathBuf>,
    previous: Option<Id>,
    text: String,
    cancelled: oneshot::Receiver<()>,
}

struct Active {
    turn: Option<String>,
    cancel: Option<oneshot::Sender<()>>,
}

impl PiAdapter {
    pub async fn open(
        executable: &Path,
        workspace: &Path,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let config = env::var_os("PI_CODING_AGENT_DIR")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".pi/agent")))
            .filter(|path| path.is_absolute())
            .ok_or(Error::Unavailable)?;
        let sessions = env::var_os("PI_CODING_AGENT_SESSION_DIR")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Self::open_configured(
            executable,
            workspace,
            config,
            sessions,
            TurnTimeouts::from_environment()?,
        )
        .await
    }

    #[cfg(all(test, unix))]
    async fn open_with_config(
        executable: &Path,
        workspace: &Path,
        config: PathBuf,
        sessions: Option<PathBuf>,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        Self::open_configured(
            executable,
            workspace,
            config,
            sessions,
            TurnTimeouts::default(),
        )
        .await
    }

    async fn open_configured(
        executable: &Path,
        workspace: &Path,
        config: PathBuf,
        sessions: Option<PathBuf>,
        timeouts: TurnTimeouts,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let executable = if executable.components().count() > 1 {
            executable.canonicalize().map_err(|_| Error::Unavailable)?
        } else {
            executable.to_path_buf()
        };
        let directory = history::Directory::new(&config, sessions, workspace)?;
        rpc::probe(&executable).await?;
        let (events, receiver) = mpsc::channel(64);
        Ok((
            Self(Arc::new(Inner {
                executable,
                history: directory,
                events,
                timeouts,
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
        let turn = turn_id.clone();
        if text.trim().is_empty() || text.len() > 256 * 1024 {
            return Err(Error::InvalidRequest);
        }
        let directory = self.0.history.clone();
        let existing = tokio::task::spawn_blocking(move || {
            let mut record = directory.locate(session)?;
            let previous = record.last_entry()?;
            Ok((record, previous))
        })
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
        let (cwd, path, previous) = match existing {
            Ok((record, previous)) => (
                record.session.directory.ok_or(Error::InvalidRequest)?,
                Some(record.path),
                previous,
            ),
            Err(Error::Missing) => (
                state
                    .reserved
                    .get(&session)
                    .cloned()
                    .ok_or(Error::Missing)?,
                None,
                None,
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
            let process = self.launch_process(session, cwd.clone(), path.as_deref())?;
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
            .try_send(Prompt {
                turn: turn.clone(),
                path,
                previous,
                text: text.to_owned(),
                cancelled,
            })
            .map_err(|_| Error::Unavailable)?;
        process.dispatched.insert(turn);
        process.active = Some(Active {
            turn: None,
            cancel: Some(cancel),
        });
        Ok(StartOutcome::Reported)
    }

    fn launch_process(
        &self,
        session: Uuid,
        cwd: PathBuf,
        path: Option<&Path>,
    ) -> Result<Process, Error> {
        let mut connection = rpc::launch(
            &self.0.executable,
            &cwd,
            &self.0.history.config,
            self.0.history.sessions.as_deref(),
            session,
            path,
        )?;
        let (turns, mut queue) = mpsc::channel::<Prompt>(1);
        let (shutdown, mut stopped) = oneshot::channel();
        let (closed, observed) = watch::channel(false);
        let events = self.0.events.clone();
        let adapter = Arc::downgrade(&self.0);
        let timeouts = self.0.timeouts;
        let directory = cwd.clone();
        tokio::spawn(async move {
            let mut terminal = None;
            for index in 0..SESSION_MAX_TURNS_PER_PROCESS {
                let prompt = tokio::select! {
                    prompt = queue.recv() => prompt,
                    () = connection.wait_for_disconnect() => None,
                    _ = &mut stopped => None,
                    () = tokio::time::sleep(SESSION_IDLE_TIMEOUT) => None,
                    () = events.closed() => None,
                };
                let Some(prompt) = prompt else { break };
                let mut turn =
                    rpc::Turn::new(session, prompt.turn.clone(), &events, adapter.clone());
                let status = turn
                    .drive(&mut connection, &directory, prompt, index != 0, timeouts)
                    .await;
                if status != TurnStatus::Completed || index + 1 == SESSION_MAX_TURNS_PER_PROCESS {
                    terminal = Some((turn, status));
                    break;
                }
                let event = turn.finish(status).await;
                if let Some(adapter) = adapter.upgrade()
                    && let Ok(mut state) = adapter.sessions.lock()
                {
                    state.reserved.remove(&session);
                    if let Some(process) = state.processes.get_mut(&session) {
                        process.active = None;
                    }
                }
                if events.send(event).await.is_err() {
                    break;
                }
            }
            queue.close();
            if let Some(adapter) = adapter.upgrade()
                && let Ok(mut state) = adapter.sessions.lock()
                && let Some(process) = state.processes.get_mut(&session)
            {
                process.shutdown.take();
            }
            let unreaped = connection.close().await;
            let reaped = unreaped.is_none();
            let terminal = match terminal {
                Some((turn, status)) => Some(
                    turn.finish(if !reaped && status != TurnStatus::Failed {
                        TurnStatus::Unknown
                    } else {
                        status
                    })
                    .await,
                ),
                None => queue.try_recv().ok().map(|prompt| Event::Unconfirmed {
                    session_id: session.to_string(),
                    turn: TurnIdentity {
                        native_id: String::new(),
                        public_hint: Some(prompt.turn),
                    },
                    status: TurnStatus::Failed,
                }),
            };
            if let Some(adapter) = adapter.upgrade()
                && let Ok(mut state) = adapter.sessions.lock()
            {
                if matches!(
                    terminal,
                    Some(
                        Event::Finished { .. }
                            | Event::Unconfirmed {
                                status: TurnStatus::Unknown,
                                ..
                            }
                    )
                ) {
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
            if let Some(event) = terminal {
                let _ = events.send(event).await;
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
        let mut state = self.0.sessions.lock().map_err(|_| Error::Unavailable)?;
        let active = state
            .processes
            .get_mut(&session)
            .and_then(|process| process.active.as_mut())
            .filter(|active| active.turn.as_deref() == Some(turn_id))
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
        let root = std::env::temp_dir().join(format!("omuvo-pi-reap-{}", Uuid::new_v4()));
        let workspace = root.join("workspace");
        let config = root.join("config");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let directory = history::Directory::new(&config, None, &workspace).unwrap();
        let (events, _rx) = mpsc::channel(4);
        let adapter = PiAdapter(Arc::new(Inner {
            executable: PathBuf::from("pi"),
            history: directory,
            events,
            timeouts: TurnTimeouts::default(),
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
