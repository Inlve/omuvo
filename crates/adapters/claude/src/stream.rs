use std::{collections::HashSet, path::Path, process::Stdio, sync::Arc, time::Duration};

use omuvo_agent_core::{
    NativeItem, SESSION_IDLE_TIMEOUT, TURN_DISPATCH_TIMEOUT, TurnIdentity, TurnTimeouts,
};
use omuvo_protocol::{Id, TextStatus, TurnStatus};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};
use uuid::Uuid;

use crate::{
    Error, Event,
    controls::{CLI_VERSION, Controls, SETTINGS, TurnControls},
    history::{assistant_item, assistant_model, public_text, user_item},
    turn_identity,
};

const MAX_HELP_BYTES: u64 = 256 * 1024;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: usize = 32 * 1024;
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_API_MESSAGES: usize = 128;
const OPTIONS: &[&str] = &[
    "--bare",
    "--safe-mode",
    "--print",
    "--verbose",
    "--input-format",
    "--output-format",
    "--include-partial-messages",
    "--replay-user-messages",
    "--disable-slash-commands",
    "--tools",
    "--permission-mode",
    "--permission-prompts",
    "--setting-sources",
    "--strict-mcp-config",
    "--mcp-config",
    "--session-id",
    "--resume",
];

fn scrub_omuvo_env(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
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
        .stderr(Stdio::null())
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_TELEMETRY", "1")
        .env("DISABLE_ERROR_REPORTING", "1")
        .env("DISABLE_AUTOUPDATER", "1");
    scrub_omuvo_env(&mut command);
    command
}

pub(crate) async fn probe(executable: &Path, cwd: &Path, controlled: bool) -> Result<(), Error> {
    probe_output(executable, cwd, "--help", |help| {
        OPTIONS
            .iter()
            .copied()
            .chain(controlled.then_some("--settings"))
            .all(|flag| {
                help.lines().any(|line| {
                    line.trim_start()
                        .split(|letter: char| letter.is_whitespace() || letter == ',')
                        .take(3)
                        .any(|word| word == flag)
                })
            })
    })
    .await?;
    if controlled {
        probe_output(executable, cwd, "--version", |version| {
            version.trim() == CLI_VERSION
        })
        .await?;
    }
    Ok(())
}

async fn probe_output(
    executable: &Path,
    cwd: &Path,
    argument: &str,
    check: impl FnOnce(&str) -> bool,
) -> Result<(), Error> {
    let mut child = command(executable, cwd)
        .arg(argument)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|_| Error::Unavailable)?;
    let stdout = child.stdout.take().ok_or(Error::Unavailable)?;
    timeout(Duration::from_secs(5), async move {
        let mut help = String::new();
        stdout
            .take(MAX_HELP_BYTES + 1)
            .read_to_string(&mut help)
            .await
            .map_err(|_| Error::Unavailable)?;
        if help.len() as u64 > MAX_HELP_BYTES
            || !child.wait().await.is_ok_and(|status| status.success())
            || !check(&help)
        {
            return Err(Error::Unavailable);
        }
        Ok(())
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

pub(crate) struct Connection {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    line: Vec<u8>,
    messages: HashSet<String>,
    controls: Option<TurnControls>,
}

pub(crate) struct Turn {
    pub id: Uuid,
    pub text: String,
    pub cancelled: oneshot::Receiver<()>,
}

pub(crate) fn launch(
    executable: &Path,
    cwd: &Path,
    config: &Path,
    session: Uuid,
    resumed: bool,
    controls: Option<Arc<Controls>>,
) -> Result<Connection, Error> {
    let mut command = command(executable, cwd);
    command
        .env("CLAUDE_CONFIG_DIR", config)
        .stdin(Stdio::piped())
        .args([
            "--bare",
            "--safe-mode",
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--replay-user-messages",
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            if resumed { "--resume" } else { "--session-id" },
        ])
        .arg(session.to_string());
    if controls.is_some() {
        command.args([
            "--tools",
            "Read",
            "--permission-mode",
            "manual",
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
            "--setting-sources",
            "",
            "--settings",
            SETTINGS,
        ]);
    } else {
        command.args([
            "--tools",
            "",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--setting-sources",
            "user",
        ]);
    }
    let mut child = command.spawn().map_err(|_| Error::Unavailable)?;
    let stdin = child.stdin.take().ok_or(Error::Unavailable)?;
    let stdout = child.stdout.take().ok_or(Error::Unavailable)?;
    Ok(Connection {
        child,
        stdin,
        stdout: BufReader::new(stdout),
        line: Vec::new(),
        messages: HashSet::new(),
        controls: controls.map(|controls| TurnControls::new(controls, cwd)),
    })
}

impl Connection {
    pub(crate) async fn next_turn(
        &mut self,
        turns: &mut mpsc::Receiver<Turn>,
        shutdown: &mut oneshot::Receiver<()>,
        events: &mpsc::Sender<Event>,
    ) -> Option<Turn> {
        let idle = tokio::time::sleep(SESSION_IDLE_TIMEOUT);
        tokio::pin!(idle);
        loop {
            tokio::select! {
                biased;
                _ = &mut *shutdown => return None,
                _ = events.closed() => return None,
                _ = &mut idle => return None,
                turn = turns.recv() => return turn,
                frame = self.next_frame() => {
                    if frame.is_err() {
                        return None;
                    }
                }
            }
        }
    }

    pub(crate) async fn drive(
        &mut self,
        session: Uuid,
        mut turn: Turn,
        events: &mpsc::Sender<Event>,
        timeouts: TurnTimeouts,
    ) -> (TurnStatus, bool) {
        match turn.cancelled.try_recv() {
            Ok(()) => return (self.interrupt().await, false),
            Err(oneshot::error::TryRecvError::Closed) => return (TurnStatus::Unknown, false),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        let mut projection = Projection::new(session, turn.id, &turn.text);
        let mut controls = self.controls.take();
        let status = tokio::select! {
            biased;
            result = self.exchange(&turn.text, &mut projection, events, controls.as_mut(), timeouts) => {
                result.unwrap_or(TurnStatus::Unknown)
            }
            stop = &mut turn.cancelled => {
                if stop.is_ok() { self.interrupt().await } else { TurnStatus::Unknown }
            }
            _ = events.closed() => TurnStatus::Unknown,
        };
        if let Some(controls) = &mut controls {
            let _ = timeout(
                EXIT_TIMEOUT,
                controls.settle(&projection.session, &projection.turn, events, None),
            )
            .await;
        }
        self.controls = controls;
        (status, projection.confirmed)
    }

    async fn interrupt(&mut self) -> TurnStatus {
        if matches!(self.child.try_wait(), Ok(None))
            && matches!(timeout(EXIT_TIMEOUT, self.child.kill()).await, Ok(Ok(())))
        {
            TurnStatus::Stopped
        } else {
            TurnStatus::Unknown
        }
    }

    async fn exchange(
        &mut self,
        text: &str,
        projection: &mut Projection,
        events: &mpsc::Sender<Event>,
        mut controls: Option<&mut TurnControls>,
        timeouts: TurnTimeouts,
    ) -> Result<TurnStatus, Error> {
        let started = Instant::now();
        let mut watchdog = timeouts.watchdog();
        let input = json!({
            "type": "user",
            "session_id": projection.session,
            "uuid": projection.turn.native_id,
            "parent_tool_use_id": null,
            "message": {
                "role": "user",
                "content": [{"type": "text", "text": text}],
            },
        });
        timeout_at(
            started + watchdog.deadline().min(TURN_DISPATCH_TIMEOUT),
            self.write(&input),
        )
        .await
        .map_err(|_| Error::OutcomeUnknown)??;
        let mut controlled_init = false;
        loop {
            let deadline = started + watchdog.deadline();
            if Instant::now() >= deadline {
                return Err(Error::OutcomeUnknown);
            }
            let incoming = timeout_at(deadline, async {
                if let Some(control) = controls.as_deref_mut() {
                    tokio::select! {
                        frame = self.next_frame() => frame.map(Incoming::Frame),
                        answer = control.next_answer() => control.decide(answer).map(Incoming::Decision),
                    }
                } else {
                    self.next_frame().await.map(Incoming::Frame)
                }
            })
            .await
            .map_err(|_| Error::OutcomeUnknown)??;
            if Instant::now() >= deadline {
                return Err(Error::OutcomeUnknown);
            }
            let frame = match incoming {
                Incoming::Frame(frame) => frame,
                Incoming::Decision(response) => {
                    watchdog.update(started.elapsed(), true, false);
                    timeout_at(started + watchdog.deadline(), self.write(&response))
                        .await
                        .map_err(|_| Error::OutcomeUnknown)??;
                    continue;
                }
            };
            let (status, progress) = timeout_at(deadline, async {
                let mut progress = projection.recognizes_progress(&frame);
                if let Some(control) = controls.as_deref_mut() {
                    if frame["type"] == "system" && frame["subtype"] == "init" {
                        if controlled_init || !valid_controlled_init(&frame) {
                            return Err(Error::OutcomeUnknown);
                        }
                        controlled_init = true;
                    }
                    if frame["type"] == "control_request"
                        && !(controlled_init && projection.confirmed)
                    {
                        return Err(Error::OutcomeUnknown);
                    }
                    if let Some(response) = control
                        .apply(&frame, &projection.session, &projection.turn, events)
                        .await?
                    {
                        self.write(&response).await?;
                    }
                    if control.take_follow_up() {
                        projection.message = None;
                        projection.follow_up = true;
                        progress = true;
                    }
                }
                let status = projection.apply(&frame, &mut self.messages, events).await?;
                Ok((status, progress))
            })
            .await
            .map_err(|_| Error::OutcomeUnknown)??;
            if let Some(status) = status {
                return if controls
                    .as_ref()
                    .is_some_and(|control| control.has_pending())
                {
                    Err(Error::OutcomeUnknown)
                } else {
                    Ok(status)
                };
            }
            watchdog.update(
                started.elapsed(),
                progress,
                controls
                    .as_ref()
                    .is_some_and(|control| control.awaiting_decision()),
            );
        }
    }

    async fn write(&mut self, value: &Value) -> Result<(), Error> {
        let mut input = serde_json::to_vec(value).map_err(|_| Error::InvalidRequest)?;
        input.push(b'\n');
        self.stdin
            .write_all(&input)
            .await
            .map_err(|_| Error::OutcomeUnknown)
    }

    async fn next_frame(&mut self) -> Result<Value, Error> {
        loop {
            let chunk = self
                .stdout
                .fill_buf()
                .await
                .map_err(|_| Error::OutcomeUnknown)?;
            if chunk.is_empty() {
                return Err(Error::OutcomeUnknown);
            }
            let end = chunk.iter().position(|byte| *byte == b'\n');
            let size = end.map_or(chunk.len(), |end| end + 1);
            if self.line.len() + size > MAX_FRAME_BYTES {
                return Err(Error::OutcomeUnknown);
            }
            self.line.extend_from_slice(&chunk[..size]);
            self.stdout.consume(size);
            if end.is_some() {
                let result = serde_json::from_slice(&self.line).map_err(|_| Error::OutcomeUnknown);
                self.line.clear();
                return result;
            }
        }
    }

    pub(crate) async fn close(mut self, graceful: bool) -> Option<Child> {
        drop(self.stdin);
        if graceful && matches!(timeout(EXIT_TIMEOUT, self.child.wait()).await, Ok(Ok(_))) {
            return None;
        }
        if matches!(timeout(EXIT_TIMEOUT, self.child.kill()).await, Ok(Ok(())))
            || matches!(self.child.try_wait(), Ok(Some(_)))
        {
            None
        } else {
            Some(self.child)
        }
    }
}

enum Incoming {
    Frame(Value),
    Decision(Value),
}

fn valid_controlled_init(frame: &Value) -> bool {
    frame["tools"] == json!(["Read"])
        && frame["mcp_servers"] == json!([])
        && frame["skills"] == json!([])
        && frame["slash_commands"] == json!([])
        && frame["permissionMode"] == "default"
        && frame["plugins"]
            .as_array()
            .is_some_and(|plugins| plugins.iter().all(|plugin| plugin["path"] == "builtin"))
}

struct Projection {
    session: String,
    turn: TurnIdentity,
    user: Option<NativeItem>,
    assistant: NativeItem,
    sent_bytes: usize,
    fallback: String,
    confirmed: bool,
    message: Option<String>,
    model: Option<Id>,
    follow_up: bool,
    follow_up_message: bool,
}

impl Projection {
    fn new(session: Uuid, turn: Uuid, text: &str) -> Self {
        let identity = turn_identity(turn);
        let public = identity
            .public_hint
            .as_ref()
            .expect("UUID turn has a public hint");
        Self {
            session: session.to_string(),
            user: Some(user_item(public, text)),
            assistant: assistant_item(public, "", TextStatus::Streaming),
            turn: identity,
            sent_bytes: 0,
            fallback: String::new(),
            confirmed: false,
            message: None,
            model: None,
            follow_up: false,
            follow_up_message: false,
        }
    }

    fn recognizes_progress(&self, frame: &Value) -> bool {
        if frame["session_id"].as_str() != Some(&self.session)
            || !frame["parent_tool_use_id"].is_null()
        {
            return false;
        }
        let event = &frame["event"];
        let message = frame["api_message_id"].as_str();
        match frame["type"].as_str() {
            Some("user") => !self.confirmed && frame["uuid"].as_str() == Some(&self.turn.native_id),
            Some("stream_event") if event["type"] == "message_start" => {
                message.is_some_and(|id| {
                    !id.is_empty() && id.len() <= 1024 && Some(id) != self.message.as_deref()
                }) && (self.matches_input(frame)
                    || (self.follow_up && frame["user_message_uuid"].is_null()))
            }
            Some("stream_event") if event["type"] == "content_block_delta" => {
                if message.is_none() || message != self.message.as_deref() {
                    return false;
                }
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => delta["text"]
                        .as_str()
                        .is_some_and(|value| !value.is_empty()),
                    Some("thinking_delta") => delta["thinking"]
                        .as_str()
                        .is_some_and(|value| !value.is_empty()),
                    Some("input_json_delta") => delta["partial_json"]
                        .as_str()
                        .is_some_and(|value| !value.is_empty()),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    async fn apply(
        &mut self,
        frame: &Value,
        messages: &mut HashSet<String>,
        events: &mpsc::Sender<Event>,
    ) -> Result<Option<TurnStatus>, Error> {
        match frame["type"].as_str() {
            Some("stream_event" | "assistant" | "result") => {
                if frame["session_id"].as_str() != Some(&self.session) {
                    return Err(Error::OutcomeUnknown);
                }
            }
            Some("system") if frame["subtype"] == "init" => {
                if frame["session_id"].as_str() != Some(&self.session) {
                    return Err(Error::OutcomeUnknown);
                }
                return Ok(None);
            }
            Some("user")
                if frame["session_id"].as_str() == Some(&self.session)
                    && frame["uuid"].as_str() == Some(&self.turn.native_id)
                    && frame["parent_tool_use_id"].is_null() =>
            {
                self.confirm(events).await?;
                return Ok(None);
            }
            _ => return Ok(None),
        }
        if !frame["parent_tool_use_id"].is_null() {
            return Ok(None);
        }
        match frame["type"].as_str() {
            Some("stream_event") => {
                let event = &frame["event"];
                let message = frame["api_message_id"].as_str();
                let follow_up = self.follow_up && frame["user_message_uuid"].is_null();
                if event["type"] == "message_start" && (self.matches_input(frame) || follow_up) {
                    let Some(id) = message.filter(|id| !id.is_empty() && id.len() <= 1024) else {
                        return Ok(None);
                    };
                    if self.message.as_deref() != Some(id) {
                        if messages.len() >= MAX_API_MESSAGES || !messages.insert(id.to_owned()) {
                            return Err(Error::OutcomeUnknown);
                        }
                        self.message = Some(id.to_owned());
                        self.confirm(events).await?;
                        self.report_model(&event["message"], events).await?;
                    }
                    self.follow_up = false;
                    self.follow_up_message = follow_up;
                }
                if event["type"] == "content_block_delta"
                    && self.message.is_some()
                    && message == self.message.as_deref()
                    && event["delta"]["type"] == "text_delta"
                    && let Some(text) = event["delta"]["text"].as_str()
                {
                    self.emit(text, events).await?;
                }
            }
            Some("assistant") => {
                let message = &frame["message"];
                if (self.matches_input(frame)
                    || (self.follow_up_message
                        && frame["user_message_uuid"].is_null()
                        && self.message.is_some()
                        && message["id"].as_str() == self.message.as_deref()))
                    && frame["is_error"] != true
                    && frame["error"].is_null()
                {
                    if self.message.is_none() || message["id"].as_str() == self.message.as_deref() {
                        self.report_model(message, events).await?;
                    }
                    if self.sent_bytes == 0
                        && let Some(text) = public_text(&message["content"])
                    {
                        self.fallback.push_str(
                            &text[..text.floor_char_boundary(
                                (MAX_STREAM_BYTES - self.fallback.len()).min(text.len()),
                            )],
                        );
                    }
                }
            }
            Some("result") => {
                if frame["user_message_uuid"].is_null() {
                    return Err(Error::OutcomeUnknown);
                }
                if !self.matches_input(frame) {
                    return Ok(None);
                }
                let status = match (frame["is_error"].as_bool(), frame["subtype"].as_str()) {
                    (Some(false), Some("success")) => TurnStatus::Completed,
                    (Some(true), Some(_)) => TurnStatus::Failed,
                    _ => return Err(Error::OutcomeUnknown),
                };
                if status == TurnStatus::Completed && self.sent_bytes == 0 {
                    let fallback = std::mem::take(&mut self.fallback);
                    self.emit(&fallback, events).await?;
                }
                if status == TurnStatus::Completed {
                    self.confirm(events).await?;
                }
                return Ok(Some(status));
            }
            _ => {}
        }
        Ok(None)
    }

    fn matches_input(&self, frame: &Value) -> bool {
        frame["user_message_uuid"].as_str() == Some(&self.turn.native_id)
    }

    async fn report_model(
        &mut self,
        message: &Value,
        events: &mpsc::Sender<Event>,
    ) -> Result<(), Error> {
        let Some(model) =
            assistant_model(message).filter(|model| self.model.as_ref() != Some(model))
        else {
            return Ok(());
        };
        self.confirm(events).await?;
        events
            .send(Event::ModelReported {
                session_id: self.session.clone(),
                turn: self.turn.clone(),
                model: model.clone(),
            })
            .await
            .map_err(|_| Error::Unavailable)?;
        self.model = Some(model);
        Ok(())
    }

    async fn confirm(&mut self, events: &mpsc::Sender<Event>) -> Result<(), Error> {
        if !self.confirmed {
            events
                .send(Event::Started {
                    session_id: self.session.clone(),
                    turn: self.turn.clone(),
                    user: self.user.take(),
                })
                .await
                .map_err(|_| Error::Unavailable)?;
            self.confirmed = true;
        }
        Ok(())
    }

    async fn emit(&mut self, text: &str, events: &mpsc::Sender<Event>) -> Result<(), Error> {
        let budget = MAX_STREAM_BYTES.saturating_sub(self.sent_bytes);
        let text = &text[..text.floor_char_boundary(budget.min(text.len()))];
        if !text.is_empty() {
            self.confirm(events).await?;
            if self.sent_bytes == 0 {
                events
                    .send(Event::Item {
                        session_id: self.session.clone(),
                        turn: self.turn.clone(),
                        item: self.assistant.clone(),
                    })
                    .await
                    .map_err(|_| Error::Unavailable)?;
            }
            events
                .send(Event::Text {
                    session_id: self.session.clone(),
                    turn: self.turn.clone(),
                    item: self.assistant.key.clone(),
                    text: text.to_owned(),
                })
                .await
                .map_err(|_| Error::Unavailable)?;
            self.sent_bytes += text.len();
        }
        Ok(())
    }
}

#[cfg(test)]
mod supervision_tests {
    use super::*;

    #[tokio::test]
    async fn reports_only_distinct_models_from_the_bound_main_message() {
        let session = Uuid::new_v4();
        let turn = Uuid::new_v4();
        let mut projection = Projection::new(session, turn, "hello");
        let mut messages = HashSet::new();
        let (events, mut receiver) = mpsc::channel(10);
        let mut frame = json!({
            "type": "stream_event", "session_id": session.to_string(),
            "user_message_uuid": Uuid::new_v4().to_string(), "api_message_id": "first",
            "event": {"type": "message_start",
                "message": {"role": "assistant", "model": "fixture-first"}}
        });
        projection
            .apply(&frame, &mut messages, &events)
            .await
            .unwrap();
        assert!(receiver.try_recv().is_err());
        frame["user_message_uuid"] = json!(turn.to_string());
        frame["parent_tool_use_id"] = json!("child");
        projection
            .apply(&frame, &mut messages, &events)
            .await
            .unwrap();
        assert!(receiver.try_recv().is_err());
        frame["parent_tool_use_id"] = Value::Null;
        projection
            .apply(&frame, &mut messages, &events)
            .await
            .unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Event::Started { .. }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Event::ModelReported { session_id, turn: observed, model }
                if session_id == session.to_string()
                    && observed.native_id == turn.to_string()
                    && model.as_str() == "fixture-first"
        ));
        frame["event"]["message"]["model"] = json!("fixture-duplicate");
        projection
            .apply(&frame, &mut messages, &events)
            .await
            .unwrap();
        assert!(receiver.try_recv().is_err());
        let mut assistant = json!({
            "type": "assistant", "session_id": session.to_string(),
            "user_message_uuid": turn.to_string(),
            "message": {"id": "stale", "role": "assistant", "model": "fixture-next"}
        });
        projection
            .apply(&assistant, &mut messages, &events)
            .await
            .unwrap();
        assert!(receiver.try_recv().is_err());
        assistant["message"]["id"] = json!("first");
        projection
            .apply(&assistant, &mut messages, &events)
            .await
            .unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Event::ModelReported { model, .. } if model.as_str() == "fixture-next"
        ));
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn only_bound_native_progress_extends_the_turn_after_the_text_limit() {
        let session = Uuid::new_v4();
        let turn = Uuid::new_v4();
        let mut projection = Projection::new(session, turn, "hello");
        let mut messages = HashSet::new();
        let (events, _receiver) = mpsc::channel(1);
        let start = json!({
            "type": "stream_event", "session_id": session.to_string(), "user_message_uuid": turn.to_string(),
            "api_message_id": "current", "event": {"type": "message_start"}
        });
        assert!(projection.recognizes_progress(&start));
        projection
            .apply(&start, &mut messages, &events)
            .await
            .unwrap();
        assert!(!projection.recognizes_progress(&start));
        projection.sent_bytes = MAX_STREAM_BYTES;

        let mut delta = json!({
            "type": "stream_event", "session_id": session.to_string(), "api_message_id": "current",
            "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "private"}}
        });
        assert!(projection.recognizes_progress(&delta));
        delta["api_message_id"] = json!("old");
        assert!(!projection.recognizes_progress(&delta));
        delta["api_message_id"] = json!("current");
        delta["event"]["delta"]["thinking"] = json!("");
        assert!(!projection.recognizes_progress(&delta));
    }

    #[test]
    fn command_scrubs_omuvo_env_vars() {
        let cmd = command(Path::new("claude"), Path::new("."));
        let removed: Vec<String> = cmd
            .as_std()
            .get_envs()
            .filter(|&(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for (key, _) in std::env::vars_os() {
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
        assert!(cmd.as_std().get_envs().all(|(k, v)| {
            !(v.is_some()
                && k.to_string_lossy()
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("omuvo_")))
        }));
    }
}
