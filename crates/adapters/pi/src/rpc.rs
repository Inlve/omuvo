use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Weak,
    time::Duration,
};

use omuvo_agent_core::{ItemKey, TURN_DISPATCH_TIMEOUT, TurnTimeouts, reported_model};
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

fn native_progress(frame: &Value) -> bool {
    match frame["type"].as_str() {
        Some("message_start" | "message_end") => frame["message"]["role"] == "assistant",
        Some("message_update") => {
            let event = &frame["assistantMessageEvent"];
            matches!(
                event["type"].as_str(),
                Some("text_delta" | "thinking_delta" | "toolcall_delta")
            ) && event["delta"]
                .as_str()
                .is_some_and(|delta| !delta.is_empty())
        }
        _ => false,
    }
}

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

fn scrub_omuvo_env(command: &mut Command) {
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy();
        if name
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("omuvo_"))
        {
            command.env_remove(key);
        }
    }
}

fn command(executable: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .current_dir(cwd)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    scrub_omuvo_env(&mut command);
    command
}

pub(crate) fn launch(
    executable: &Path,
    cwd: &Path,
    config: &Path,
    sessions: Option<&Path>,
    session: Uuid,
    path: Option<&Path>,
) -> Result<Connection, Error> {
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
    let mut child = command.spawn().map_err(|_| Error::Unavailable)?;
    let rpc = Rpc::open(&mut child).ok_or(Error::Unavailable)?;
    Ok(Connection { child, rpc })
}

pub(crate) struct Connection {
    child: Child,
    rpc: Rpc,
}

impl Connection {
    pub async fn wait_for_disconnect(&mut self) {
        while self.rpc.receive().await.is_ok() {}
    }

    pub async fn close(self) -> Option<Child> {
        let Self { mut child, rpc } = self;
        drop(rpc.input);
        let exited = timeout(STOP_TIMEOUT, async {
            let mut output = rpc.output.take(FRAME_LIMIT as u64);
            let mut sink = tokio::io::sink();
            let (result, _) = tokio::join!(child.wait(), tokio::io::copy(&mut output, &mut sink));
            result
        })
        .await;
        if matches!(exited, Ok(Ok(_)))
            || matches!(timeout(STOP_TIMEOUT, child.kill()).await, Ok(Ok(())))
            || matches!(child.try_wait(), Ok(Some(_)))
        {
            None
        } else {
            Some(child)
        }
    }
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

    async fn request(&mut self, command: &str, args: Value, id: &str) -> Result<Value, Error> {
        self.send(args).await?;
        loop {
            let frame = self.receive().await?;
            if response(&frame, command, id) {
                return if frame["success"] == true {
                    Ok(frame)
                } else {
                    Err(Error::Unavailable)
                };
            }
        }
    }
}

fn response(frame: &Value, command: &str, id: &str) -> bool {
    frame["type"] == "response" && frame["id"] == id && frame["command"] == command
}

pub(crate) struct Turn<'a> {
    session: Uuid,
    public_id: Id,
    events: &'a mpsc::Sender<Event>,
    adapter: Weak<Inner>,
    request_id: Uuid,
    native: Option<TurnIdentity>,
    model: Option<Id>,
    streamed: usize,
    projected: bool,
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
            request_id: Uuid::new_v4(),
            native: None,
            model: None,
            streamed: 0,
            projected: false,
            outcome: TurnStatus::Unknown,
            final_item: None,
        }
    }

    pub async fn drive(
        &mut self,
        connection: &mut Connection,
        cwd: &Path,
        command: super::Prompt,
        reused: bool,
        timeouts: TurnTimeouts,
    ) -> TurnStatus {
        if reused && command.previous.is_none() {
            return TurnStatus::Failed;
        }
        let rpc = &mut connection.rpc;
        let ready = timeout(START_TIMEOUT, self.preflight(rpc, cwd, &command)).await;
        if let Ok(Ok(())) = ready {
            self.run(
                rpc,
                command.previous.as_ref(),
                &command.text,
                command.cancelled,
                timeouts,
            )
            .await
            .unwrap_or(TurnStatus::Unknown)
        } else {
            TurnStatus::Failed
        }
    }

    pub async fn finish(mut self, result: TurnStatus) -> Event {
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
        let session_id = self.session.to_string();
        match self.native {
            Some(turn) => Event::Finished {
                session_id,
                turn,
                status: result,
            },
            None => Event::Unconfirmed {
                session_id,
                turn: TurnIdentity {
                    native_id: String::new(),
                    public_hint: Some(self.public_id),
                },
                status: result,
            },
        }
    }

    async fn preflight(
        &self,
        rpc: &mut Rpc,
        cwd: &Path,
        command: &super::Prompt,
    ) -> Result<(), Error> {
        let id = format!("{}:state", self.request_id);
        let state = rpc
            .request("get_state", json!({"id":id,"type":"get_state"}), &id)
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
            || state["pendingMessageCount"].as_u64() != Some(0)
            || !command
                .path
                .as_deref()
                .map_or(exact_new_file, |path| path == file)
        {
            return Err(Error::Unavailable);
        }
        if let Some(previous) = &command.previous {
            let id = format!("{}:cursor", self.request_id);
            let entries = rpc
                .request(
                    "get_entries",
                    json!({"id":id,"type":"get_entries","since":previous.as_str()}),
                    &id,
                )
                .await?;
            if entries["data"]["leafId"].as_str() != Some(previous.as_str())
                || !entries["data"]["entries"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
            {
                return Err(Error::Unavailable);
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        rpc: &mut Rpc,
        previous: Option<&Id>,
        text: &str,
        mut cancelled: oneshot::Receiver<()>,
        timeouts: TurnTimeouts,
    ) -> Result<TurnStatus, Error> {
        let prompt_id = format!("{}:prompt", self.request_id);
        let entries_id = format!("{}:entries", self.request_id);
        let abort_id = format!("{}:abort", self.request_id);
        match cancelled.try_recv() {
            Ok(()) => return Ok(TurnStatus::Stopped),
            Err(oneshot::error::TryRecvError::Closed) => return Err(Error::OutcomeUnknown),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        let dispatched = Instant::now();
        let mut watchdog = timeouts.watchdog();
        timeout_at(
            dispatched + watchdog.deadline().min(TURN_DISPATCH_TIMEOUT),
            rpc.send(json!({"id":prompt_id,"type":"prompt","message":text})),
        )
        .await
        .map_err(|_| Error::OutcomeUnknown)??;
        let mut stop_deadline = None;
        let mut started = false;
        let mut locating = false;
        let mut settled = None;
        let mut buffered = Vec::new();
        let mut buffered_bytes = 0;
        loop {
            let deadline = stop_deadline.unwrap_or_else(|| {
                let deadline = dispatched + watchdog.deadline();
                if started {
                    deadline
                } else {
                    deadline.min(dispatched + START_TIMEOUT)
                }
            });
            if Instant::now() >= deadline {
                return Err(Error::OutcomeUnknown);
            }
            let frame = tokio::select! {
                result = timeout_at(deadline, rpc.receive()) => result.map_err(|_| Error::OutcomeUnknown)??,
                cancel = &mut cancelled, if stop_deadline.is_none() => {
                    if cancel.is_err() {
                        return Err(Error::OutcomeUnknown);
                    }
                    let deadline = Instant::now() + STOP_TIMEOUT;
                    stop_deadline = Some(deadline);
                    timeout_at(deadline, rpc.send(json!({"id":abort_id,"type":"abort"})))
                        .await.map_err(|_| Error::OutcomeUnknown)??;
                    continue;
                }
            };
            if Instant::now() >= deadline {
                return Err(Error::OutcomeUnknown);
            }
            if response(&frame, "prompt", &prompt_id) {
                if frame["success"] == false && !started {
                    return Ok(TurnStatus::Failed);
                }
                if frame["success"] != true || frame["data"]["disposition"] != "started" || started
                {
                    return Err(Error::OutcomeUnknown);
                }
                started = true;
                watchdog.update(dispatched.elapsed(), true, false);
                continue;
            }
            if !started {
                continue;
            }
            if frame["type"] == "response" && !response(&frame, "get_entries", &entries_id) {
                continue;
            }
            if frame["type"] == "message_end" && frame["message"]["role"] == "user" {
                if locating
                    || self.native.is_some()
                    || public_text(&frame["message"]["content"]).as_deref() != Some(text)
                {
                    return Err(Error::OutcomeUnknown);
                }
                let mut query = json!({"id":entries_id,"type":"get_entries"});
                if let Some(previous) = previous {
                    query["since"] = json!(previous.as_str());
                }
                timeout_at(deadline, rpc.send(query))
                    .await
                    .map_err(|_| Error::OutcomeUnknown)??;
                locating = true;
                watchdog.update(dispatched.elapsed(), true, false);
                continue;
            }
            if !locating && self.native.is_none() {
                continue;
            }
            if locating && response(&frame, "get_entries", &entries_id) {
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
                timeout_at(deadline, self.bind(native, text))
                    .await
                    .map_err(|_| Error::OutcomeUnknown)??;
                locating = false;
                timeout_at(deadline, async {
                    for frame in buffered.drain(..) {
                        if let Some(result) = self.observe(&frame).await? {
                            settled = Some(result);
                        }
                    }
                    Ok(())
                })
                .await
                .map_err(|_| Error::OutcomeUnknown)??;
                watchdog.update(dispatched.elapsed(), true, false);
            } else if locating {
                buffered_bytes += frame.to_string().len();
                if buffered_bytes > FRAME_LIMIT || buffered.len() >= 512 {
                    return Err(Error::OutcomeUnknown);
                }
                buffered.push(frame);
            } else {
                settled = timeout_at(deadline, self.observe(&frame))
                    .await
                    .map_err(|_| Error::OutcomeUnknown)??;
                watchdog.update(dispatched.elapsed(), native_progress(&frame), false);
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
            .processes
            .get_mut(&self.session)
            .and_then(|process| process.active.as_mut())
            .ok_or(Error::OutcomeUnknown)?
            .turn = Some(native.as_str().to_owned());
        self.events
            .send(Event::Started {
                session_id: self.session.to_string(),
                turn: turn.clone(),
                user: Some(item(&native, &self.public_id, text, None)),
            })
            .await
            .map_err(|_| Error::OutcomeUnknown)?;
        self.native = Some(turn);
        Ok(())
    }

    async fn observe(&mut self, frame: &Value) -> Result<Option<TurnStatus>, Error> {
        match frame["type"].as_str() {
            Some("agent_settled") => {
                if frame["aborted"] == true {
                    return Ok(Some(TurnStatus::Stopped));
                }
                return Ok(Some(self.outcome));
            }
            Some("message_start" | "message_end") if frame["message"]["role"] == "assistant" => {}
            Some("message_update") => {}
            _ => return Ok(None),
        }
        let Some(native) = &self.native else {
            return Err(Error::OutcomeUnknown);
        };
        let native_id = Id::new(&native.native_id).map_err(|_| Error::OutcomeUnknown)?;
        let message = &frame["message"];
        if matches!(
            frame["type"].as_str(),
            Some("message_start" | "message_end")
        ) && let Some(model) = message["model"]
            .as_str()
            .and_then(reported_model)
            .filter(|model| self.model.as_ref() != Some(model))
        {
            self.events
                .send(Event::ModelReported {
                    session_id: self.session.to_string(),
                    turn: native.clone(),
                    model: model.clone(),
                })
                .await
                .map_err(|_| Error::OutcomeUnknown)?;
            self.model = Some(model);
        }
        if frame["type"] == "message_start" {
            self.outcome = TurnStatus::Unknown;
            self.streamed = 0;
            self.final_item = None;
            if self.projected {
                self.begin_assistant(native, &native_id).await?;
            }
            return Ok(None);
        }
        let assistant = &frame["assistantMessageEvent"];
        if assistant["type"] == "text_delta"
            && let Some(delta) = assistant["delta"].as_str()
        {
            let remaining = TEXT_BYTES.saturating_sub(self.streamed);
            let delta = &delta[..delta.floor_char_boundary(remaining.min(delta.len()))];
            if !delta.is_empty() {
                if !self.projected {
                    self.begin_assistant(native, &native_id).await?;
                    self.projected = true;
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
        if frame["type"] == "message_end" && message["role"] == "assistant" {
            self.outcome = assistant_outcome(message);
            self.final_item = public_text(&message["content"]).map(|text| {
                item(
                    &native_id,
                    &self.public_id,
                    &text,
                    Some(text_status(self.outcome)),
                )
            });
        }
        Ok(None)
    }

    async fn begin_assistant(&self, turn: &TurnIdentity, native_id: &Id) -> Result<(), Error> {
        self.events
            .send(Event::Item {
                session_id: self.session.to_string(),
                turn: turn.clone(),
                item: item(native_id, &self.public_id, "", Some(TextStatus::Streaming)),
            })
            .await
            .map_err(|_| Error::OutcomeUnknown)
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

#[cfg(test)]
mod supervision_tests {
    use super::*;

    #[tokio::test]
    async fn reports_distinct_assistant_models_on_the_bound_turn() {
        let session = Uuid::new_v4();
        let id = Id::new("fixture-turn").unwrap();
        let (events, mut receiver) = mpsc::channel(10);
        let mut turn = Turn::new(session, id.clone(), &events, Weak::new());
        let mut frame = json!({
            "type": "message_start",
            "message": {"role": "assistant", "model": "fixture-first"}
        });
        assert!(matches!(
            turn.observe(&frame).await,
            Err(Error::OutcomeUnknown)
        ));
        assert!(receiver.try_recv().is_err());
        turn.native = Some(TurnIdentity {
            native_id: "12345678".to_owned(),
            public_hint: Some(id),
        });
        turn.observe(&frame).await.unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Event::ModelReported { session_id, turn, model }
                if session_id == session.to_string()
                    && turn.native_id == "12345678"
                    && model.as_str() == "fixture-first"
        ));
        frame["type"] = json!("message_end");
        turn.observe(&frame).await.unwrap();
        assert!(receiver.try_recv().is_err());
        frame["message"]["role"] = json!("user");
        frame["message"]["model"] = json!("fixture-next");
        turn.observe(&frame).await.unwrap();
        assert!(receiver.try_recv().is_err());
        frame["message"]["role"] = json!("assistant");
        turn.observe(&frame).await.unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Event::ModelReported { model, .. } if model.as_str() == "fixture-next"
        ));
    }

    #[test]
    fn pi_heartbeat_and_retry_metadata_do_not_refresh_silence() {
        assert!(!native_progress(&json!({"type": "rpc_heartbeat"})));
        assert!(!native_progress(
            &json!({"type": "agent_end", "willRetry": true})
        ));
        assert!(!native_progress(&json!({"type": "message_update",
            "assistantMessageEvent": {"type": "thinking_delta", "delta": ""}
        })));
        assert!(native_progress(&json!({"type": "message_update",
            "assistantMessageEvent": {"type": "thinking_delta", "delta": "private"}
        })));
    }

    #[test]
    fn command_scrubs_omuvo_env_vars() {
        let cmd = command(Path::new("pi"), Path::new("."));
        let removed: Vec<String> = cmd
            .as_std()
            .get_envs()
            .filter(|&(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for (key, _) in env::vars_os() {
            let name = key.to_string_lossy();
            if name
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("omuvo_"))
            {
                assert!(
                    removed.iter().any(|item| item == name.as_ref()),
                    "expected {name} to be removed"
                );
            }
        }
        // Verify helper behavior explicitly on arbitrary OMUVO_* keys via env inspection.
        assert!(cmd.as_std().get_envs().all(|(k, v)| {
            !(v.is_some()
                && k.to_string_lossy()
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("omuvo_")))
        }));
    }
}
