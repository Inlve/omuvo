use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Weak,
    time::Duration,
};

use omuvo_agent_core::ItemKey;
use omuvo_protocol::{TextStatus, TurnStatus};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};

use super::history::{TEXT_BYTES, assistant_outcome, entry_id, item, project_key, public_text};
use super::{Error, Event, Id, Inner, TurnIdentity, Uuid};

const VERSION: &str = "1.9.0";
const FRAME_LIMIT: usize = 8 * 1024 * 1024;
const START_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_TIMEOUT: Duration = Duration::from_secs(300);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const FLAGS: &[&str] = &[
    "--mode",
    "rpc",
    "--no-tools",
    "--no-extensions",
    "--no-mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
    "--no-context-files",
    "--no-approve",
    "--offline",
];

pub(crate) async fn probe(executable: &Path) -> Result<(), Error> {
    let temporary = ProbeDirectory::open()?;
    let mut command = command(executable, &temporary.0);
    command
        .env_clear()
        .env("HOME", &temporary.0)
        .env("USERPROFILE", &temporary.0);
    if let Some(path) = env::var_os("PATH") {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    if let Some(windows) = env::var_os("SystemRoot") {
        command.env("SystemRoot", windows);
    }
    let mut child = command
        .args(["--offline", "--version", "--agent-dir"])
        .arg(&temporary.0)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|_| Error::Unavailable)?;
    let stdout = child.stdout.take().ok_or(Error::Unavailable)?;
    timeout(START_TIMEOUT, async move {
        let mut version = String::new();
        stdout
            .take(128)
            .read_to_string(&mut version)
            .await
            .map_err(|_| Error::Unavailable)?;
        if version.trim() != VERSION || !child.wait().await.is_ok_and(|status| status.success()) {
            return Err(Error::Unavailable);
        }
        Ok(())
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

struct ProbeDirectory(PathBuf);

impl ProbeDirectory {
    fn open() -> Result<Self, Error> {
        let path = env::temp_dir().join(format!("omuvo-pi-probe-{}", Uuid::new_v4()));
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.create(&path).map_err(|_| Error::Unavailable)?;
        Ok(Self(path))
    }
}

impl Drop for ProbeDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(executable: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .current_dir(cwd)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

pub(crate) fn launch(
    executable: &Path,
    cwd: &Path,
    config: &Path,
    sessions: Option<&Path>,
    session: Uuid,
    path: Option<&Path>,
) -> Result<Child, Error> {
    let mut command = command(executable, cwd);
    command
        .stdin(Stdio::piped())
        .args(FLAGS)
        .arg("--agent-dir")
        .arg(config)
        .env_remove("PI_CODING_AGENT_SESSION_DIR");
    if let Some(sessions) = sessions {
        command.arg("--session-dir").arg(sessions);
    }
    if let Some(path) = path {
        command.arg("--session").arg(path);
    } else {
        command.arg("--session-id").arg(session.to_string());
    }
    command.spawn().map_err(|_| Error::Unavailable)
}

struct Rpc {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    buffer: Vec<u8>,
}

impl Rpc {
    fn open(child: &mut Child) -> Option<Self> {
        Some(Self {
            input: child.stdin.take()?,
            output: BufReader::new(child.stdout.take()?),
            buffer: Vec::new(),
        })
    }

    async fn send(&mut self, request: Value) -> Result<(), Error> {
        let mut bytes = serde_json::to_vec(&request).map_err(|_| Error::Unavailable)?;
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| Error::Unavailable)?;
        self.input.flush().await.map_err(|_| Error::Unavailable)
    }

    async fn receive(&mut self) -> Result<Value, Error> {
        loop {
            let bytes = self
                .output
                .fill_buf()
                .await
                .map_err(|_| Error::Unavailable)?;
            if bytes.is_empty() {
                return Err(Error::Unavailable);
            }
            let end = bytes.iter().position(|byte| *byte == b'\n');
            let consumed = end.map_or(bytes.len(), |end| end + 1);
            if self.buffer.len() + consumed > FRAME_LIMIT {
                return Err(Error::Capacity);
            }
            self.buffer.extend_from_slice(&bytes[..consumed]);
            self.output.consume(consumed);
            if end.is_some() {
                let frame = serde_json::from_slice(&self.buffer).map_err(|_| Error::Unavailable);
                self.buffer.clear();
                return frame;
            }
        }
    }

    async fn request(&mut self, command: &str, args: Value) -> Result<Value, Error> {
        self.send(args).await?;
        let frame = self.receive().await?;
        if !response(&frame, command) || frame["success"] != true {
            return Err(Error::Unavailable);
        }
        Ok(frame)
    }
}

fn response(frame: &Value, command: &str) -> bool {
    frame["type"] == "response" && frame["id"] == command && frame["command"] == command
}

struct Ready {
    previous: Option<String>,
}

pub(crate) struct Turn<'a> {
    session: Uuid,
    pub public_id: Id,
    events: &'a mpsc::Sender<Event>,
    adapter: Weak<Inner>,
    native: Option<TurnIdentity>,
    streamed: usize,
    outcome: TurnStatus,
    final_item: Option<omuvo_agent_core::NativeItem>,
}

impl<'a> Turn<'a> {
    pub fn new(
        session: Uuid,
        public_id: Id,
        events: &'a mpsc::Sender<Event>,
        adapter: Weak<Inner>,
    ) -> Self {
        Self {
            session,
            public_id,
            events,
            adapter,
            native: None,
            streamed: 0,
            outcome: TurnStatus::Unknown,
            final_item: None,
        }
    }

    pub async fn drive(
        &mut self,
        mut child: Child,
        cwd: &Path,
        path: Option<&Path>,
        text: &str,
        cancelled: oneshot::Receiver<()>,
    ) -> (Option<TurnIdentity>, TurnStatus) {
        let Some(mut rpc) = Rpc::open(&mut child) else {
            return (None, TurnStatus::Failed);
        };
        let ready = timeout(START_TIMEOUT, self.preflight(&mut rpc, cwd, path)).await;
        let mut result = if let Ok(Ok(ready)) = ready {
            self.run(&mut rpc, ready, text, cancelled)
                .await
                .unwrap_or(TurnStatus::Unknown)
        } else {
            TurnStatus::Failed
        };
        drop(rpc.input);
        let exited = timeout(STOP_TIMEOUT, async {
            let mut output = rpc.output.take(FRAME_LIMIT as u64);
            let mut sink = tokio::io::sink();
            let (result, _) = tokio::join!(child.wait(), tokio::io::copy(&mut output, &mut sink));
            result
        })
        .await;
        if !matches!(exited, Ok(Ok(status)) if status.success()) {
            let _ = child.kill().await;
            if self.native.is_some() || result != TurnStatus::Failed {
                result = TurnStatus::Unknown;
            }
        }
        if let Some(native) = &self.native
            && let Some(item) = self.final_item.take()
        {
            let mut item = item;
            if let omuvo_protocol::TimelineItem::Assistant { status, .. } = &mut item.projection {
                *status = text_status(result);
            }
            let _ = self
                .events
                .send(Event::Item {
                    session_id: self.session.to_string(),
                    turn: native.clone(),
                    item,
                })
                .await;
        }
        (self.native.take(), result)
    }

    async fn preflight(
        &self,
        rpc: &mut Rpc,
        cwd: &Path,
        path: Option<&Path>,
    ) -> Result<Ready, Error> {
        let state = rpc
            .request("get_state", json!({"id":"get_state","type":"get_state"}))
            .await?;
        let state = &state["data"];
        let session = self.session.to_string();
        let file = state["sessionFile"]
            .as_str()
            .map(Path::new)
            .ok_or(Error::Unavailable)?;
        let adapter = self.adapter.upgrade().ok_or(Error::Unavailable)?;
        let expected_dir = adapter.history.sessions.clone().unwrap_or_else(|| {
            adapter
                .history
                .config
                .join("sessions")
                .join(format!("{}--", project_key(cwd)))
        });
        let exact_new_file = file.parent() == Some(expected_dir.as_path())
            && file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.rsplit_once('_').is_some_and(|(_, id)| id == session))
            && file
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            && !file.exists();
        if state["sessionId"].as_str() != Some(&session)
            || state["isStreaming"] != false
            || state["isCompacting"] != false
            || !path.map_or(exact_new_file, |path| path == file)
        {
            return Err(Error::Unavailable);
        }
        let entries = rpc
            .request(
                "get_entries",
                json!({"id":"get_entries","type":"get_entries"}),
            )
            .await?;
        let previous = entries["data"]["entries"]
            .as_array()
            .ok_or(Error::Unavailable)?
            .last()
            .map(|entry| {
                entry_id(entry)
                    .map(|id| id.as_str().to_owned())
                    .ok_or(Error::Unavailable)
            })
            .transpose()?;
        Ok(Ready { previous })
    }

    async fn run(
        &mut self,
        rpc: &mut Rpc,
        ready: Ready,
        text: &str,
        mut cancelled: oneshot::Receiver<()>,
    ) -> Result<TurnStatus, Error> {
        timeout(
            START_TIMEOUT,
            rpc.send(json!({"id":"prompt","type":"prompt","message":text})),
        )
        .await
        .map_err(|_| Error::OutcomeUnknown)??;
        let mut deadline = Instant::now() + TURN_TIMEOUT;
        let mut stopping = false;
        let mut started = false;
        let mut locating = false;
        let mut settled = None;
        let mut buffered = Vec::new();
        let mut buffered_bytes = 0;
        loop {
            let frame = tokio::select! {
                result = timeout_at(deadline, rpc.receive()) => result.map_err(|_| Error::OutcomeUnknown)??,
                cancel = &mut cancelled, if !stopping => {
                    if cancel.is_err() {
                        return Err(Error::OutcomeUnknown);
                    }
                    stopping = true;
                    deadline = Instant::now() + STOP_TIMEOUT;
                    timeout_at(deadline, rpc.send(json!({"id":"abort","type":"abort"})))
                        .await.map_err(|_| Error::OutcomeUnknown)??;
                    continue;
                }
            };
            if response(&frame, "prompt") {
                if frame["success"] == false && !started {
                    return Ok(TurnStatus::Failed);
                }
                if frame["success"] != true || frame["data"]["disposition"] != "started" || started
                {
                    return Err(Error::OutcomeUnknown);
                }
                started = true;
                continue;
            }
            if !started {
                return Err(Error::OutcomeUnknown);
            }
            if frame["type"] == "message_end" && frame["message"]["role"] == "user" {
                if locating || self.native.is_some() {
                    return Err(Error::OutcomeUnknown);
                }
                let mut query = json!({"id":"get_entries","type":"get_entries"});
                if let Some(previous) = ready.previous.as_deref() {
                    query["since"] = json!(previous);
                }
                timeout_at(deadline, rpc.send(query))
                    .await
                    .map_err(|_| Error::OutcomeUnknown)??;
                locating = true;
                continue;
            }
            if locating && response(&frame, "get_entries") {
                let data = &frame["data"];
                let users = data["entries"]
                    .as_array()
                    .ok_or(Error::OutcomeUnknown)?
                    .iter()
                    .filter(|entry| {
                        entry["type"] == "message" && entry["message"]["role"] == "user"
                    })
                    .collect::<Vec<_>>();
                let [user] = users.as_slice() else {
                    return Err(Error::OutcomeUnknown);
                };
                if frame["success"] != true
                    || public_text(&user["message"]["content"]).as_deref() != Some(text)
                {
                    return Err(Error::OutcomeUnknown);
                }
                let native = entry_id(user).ok_or(Error::OutcomeUnknown)?;
                self.bind(native, text).await?;
                locating = false;
                for frame in buffered.drain(..) {
                    if let Some(result) = self.observe(&frame).await? {
                        settled = Some(result);
                    }
                }
            } else if locating {
                buffered_bytes += frame.to_string().len();
                if buffered_bytes > FRAME_LIMIT || buffered.len() >= 512 {
                    return Err(Error::OutcomeUnknown);
                }
                buffered.push(frame);
            } else if let Some(result) = self.observe(&frame).await? {
                settled = Some(result);
            }
            if let Some(result) = settled {
                return self
                    .native
                    .as_ref()
                    .map(|_| result)
                    .ok_or(Error::OutcomeUnknown);
            }
        }
    }

    async fn bind(&mut self, native: Id, text: &str) -> Result<(), Error> {
        let adapter = self.adapter.upgrade().ok_or(Error::OutcomeUnknown)?;
        let turn = TurnIdentity {
            native_id: native.as_str().to_owned(),
            public_hint: Some(self.public_id.clone()),
        };
        adapter
            .sessions
            .lock()
            .map_err(|_| Error::OutcomeUnknown)?
            .active
            .get_mut(&self.session)
            .ok_or(Error::OutcomeUnknown)?
            .turn = Some(native.as_str().to_owned());
        self.native = Some(turn.clone());
        self.events
            .send(Event::Started {
                session_id: self.session.to_string(),
                turn,
                user: Some(item(&native, &self.public_id, text, None)),
            })
            .await
            .map_err(|_| Error::OutcomeUnknown)
    }

    async fn observe(&mut self, frame: &Value) -> Result<Option<TurnStatus>, Error> {
        match frame["type"].as_str() {
            Some("agent_settled") => {
                if frame["aborted"] == true {
                    return Ok(Some(TurnStatus::Stopped));
                }
                return Ok(Some(self.outcome));
            }
            Some("message_start") if frame["message"]["role"] == "assistant" => {
                self.outcome = TurnStatus::Unknown;
                self.streamed = 0;
                return Ok(None);
            }
            Some("message_update") => {}
            Some("message_end") if frame["message"]["role"] == "assistant" => {}
            _ => return Ok(None),
        }
        let Some(native) = &self.native else {
            return Err(Error::OutcomeUnknown);
        };
        let native_id = Id::new(&native.native_id).map_err(|_| Error::OutcomeUnknown)?;
        let assistant = &frame["assistantMessageEvent"];
        if assistant["type"] == "text_delta"
            && let Some(delta) = assistant["delta"].as_str()
        {
            let remaining = TEXT_BYTES.saturating_sub(self.streamed);
            let delta = &delta[..delta.floor_char_boundary(remaining.min(delta.len()))];
            if !delta.is_empty() {
                if self.streamed == 0 {
                    self.events
                        .send(Event::Item {
                            session_id: self.session.to_string(),
                            turn: native.clone(),
                            item: item(
                                &native_id,
                                &self.public_id,
                                "",
                                Some(TextStatus::Streaming),
                            ),
                        })
                        .await
                        .map_err(|_| Error::OutcomeUnknown)?;
                }
                self.streamed += delta.len();
                self.events
                    .send(Event::Text {
                        session_id: self.session.to_string(),
                        turn: native.clone(),
                        item: ItemKey {
                            domain: "pi-assistant",
                            value: native.native_id.clone(),
                        },
                        text: delta.to_owned(),
                    })
                    .await
                    .map_err(|_| Error::OutcomeUnknown)?;
            }
        }
        let message = &frame["message"];
        if frame["type"] == "message_end" && message["role"] == "assistant" {
            self.outcome = assistant_outcome(message);
            if let Some(text) = public_text(&message["content"]) {
                self.final_item = Some(item(
                    &native_id,
                    &self.public_id,
                    &text,
                    Some(text_status(self.outcome)),
                ));
            }
        }
        Ok(None)
    }
}

fn text_status(status: TurnStatus) -> TextStatus {
    match status {
        TurnStatus::Completed => TextStatus::Completed,
        TurnStatus::Failed => TextStatus::Failed,
        TurnStatus::Stopped => TextStatus::Cancelled,
        _ => TextStatus::Unknown,
    }
}
