use std::{path::Path, process::Stdio, time::Duration};

use omuvo_agent_core::{NativeItem, TurnIdentity};
use omuvo_protocol::{TextStatus, TurnStatus};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    time::timeout,
};
use uuid::Uuid;

use crate::{
    Error, Event,
    history::{assistant_item, public_text, user_item},
    turn_identity,
};

const MAX_HELP_BYTES: u64 = 256 * 1024;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: usize = 32 * 1024;
const TURN_TIMEOUT: Duration = Duration::from_secs(300);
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
    command
}

pub(crate) async fn probe(executable: &Path, cwd: &Path) -> Result<(), Error> {
    let mut child = command(executable, cwd)
        .arg("--help")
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
            || !OPTIONS.iter().all(|flag| {
                help.lines().any(|line| {
                    line.trim_start()
                        .split(|letter: char| letter.is_whitespace() || letter == ',')
                        .take(3)
                        .any(|word| word == *flag)
                })
            })
        {
            return Err(Error::Unavailable);
        }
        Ok(())
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

pub(crate) fn launch(
    executable: &Path,
    cwd: &Path,
    config: &Path,
    session: Uuid,
    resumed: bool,
) -> Result<Child, Error> {
    command(executable, cwd)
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
            "--tools",
            "",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
            "--setting-sources",
            "user",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            if resumed { "--resume" } else { "--session-id" },
        ])
        .arg(session.to_string())
        .spawn()
        .map_err(|_| Error::Unavailable)
}

pub(crate) async fn drive(
    mut child: Child,
    text: &str,
    session: Uuid,
    turn: Uuid,
    events: &mpsc::Sender<Event>,
    mut cancelled: oneshot::Receiver<()>,
) -> (TurnStatus, bool) {
    let identity = turn_identity(turn);
    let public = identity
        .public_hint
        .as_ref()
        .expect("UUID turn has a public hint");
    let mut projection = Projection {
        session: session.to_string(),
        user: Some(user_item(public, text)),
        assistant: assistant_item(public, "", TextStatus::Streaming),
        turn: identity,
        sent_bytes: 0,
        fallback: String::new(),
        result: None,
        confirmed: false,
    };
    let result = tokio::select! {
        stop = &mut cancelled => {
            let status = if child.kill().await.is_ok() && stop.is_ok() {
                TurnStatus::Stopped
            } else {
                TurnStatus::Unknown
            };
            return (status, projection.confirmed);
        }
        result = timeout(TURN_TIMEOUT, exchange(&mut child, text, &mut projection, events)) => result,
    };
    if let Ok(Ok(status)) = result {
        (status, projection.confirmed)
    } else {
        let _ = child.kill().await;
        (TurnStatus::Unknown, projection.confirmed)
    }
}

async fn exchange(
    child: &mut Child,
    text: &str,
    projection: &mut Projection,
    events: &mpsc::Sender<Event>,
) -> Result<TurnStatus, Error> {
    let mut stdin = child.stdin.take().ok_or(Error::Unavailable)?;
    let mut input = serde_json::to_vec(&json!({
        "type": "user",
        "session_id": projection.session,
        "uuid": projection.turn.native_id,
        "parent_tool_use_id": null,
        "message": {
            "role": "user",
            "content": [{"type": "text", "text": text}],
        },
    }))
    .map_err(|_| Error::InvalidRequest)?;
    input.push(b'\n');
    stdin
        .write_all(&input)
        .await
        .map_err(|_| Error::OutcomeUnknown)?;
    stdin.shutdown().await.map_err(|_| Error::OutcomeUnknown)?;
    drop(stdin);
    let stdout = child.stdout.take().ok_or(Error::Unavailable)?;
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    while next_frame(&mut reader, &mut line).await? {
        let value: Value = serde_json::from_slice(&line).map_err(|_| Error::OutcomeUnknown)?;
        projection.apply(&value, events).await?;
    }
    let code = child.wait().await.map_err(|_| Error::OutcomeUnknown)?;
    match projection.result {
        Some(TurnStatus::Failed) => Ok(TurnStatus::Failed),
        Some(TurnStatus::Completed) if code.success() => Ok(TurnStatus::Completed),
        _ => Err(Error::OutcomeUnknown),
    }
}

async fn next_frame(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> Result<bool, Error> {
    line.clear();
    let length = reader
        .take((MAX_FRAME_BYTES + 1) as u64)
        .read_until(b'\n', line)
        .await
        .map_err(|_| Error::OutcomeUnknown)?;
    if length > MAX_FRAME_BYTES {
        return Err(Error::OutcomeUnknown);
    }
    Ok(length > 0)
}

struct Projection {
    session: String,
    turn: TurnIdentity,
    user: Option<NativeItem>,
    assistant: NativeItem,
    sent_bytes: usize,
    fallback: String,
    result: Option<TurnStatus>,
    confirmed: bool,
}

impl Projection {
    async fn apply(&mut self, frame: &Value, events: &mpsc::Sender<Event>) -> Result<(), Error> {
        match frame["type"].as_str() {
            Some("stream_event" | "assistant" | "result") => {
                if frame["session_id"].as_str() != Some(&self.session) || self.result.is_some() {
                    return Err(Error::OutcomeUnknown);
                }
            }
            Some("system") if frame["subtype"] == "init" => {
                if frame["session_id"].as_str() != Some(&self.session) {
                    return Err(Error::OutcomeUnknown);
                }
                return Ok(());
            }
            Some("user")
                if frame["session_id"].as_str() == Some(&self.session)
                    && frame["uuid"].as_str() == Some(&self.turn.native_id)
                    && frame["parent_tool_use_id"].is_null() =>
            {
                return self.confirm(events).await;
            }
            _ => return Ok(()),
        }
        if frame["parent_tool_use_id"].as_str().is_some() {
            return Ok(());
        }
        match frame["type"].as_str() {
            Some("stream_event") => {
                let event = &frame["event"];
                if event["type"] == "message_start" {
                    self.confirm(events).await?;
                }
                if event["type"] == "content_block_delta"
                    && event["delta"]["type"] == "text_delta"
                    && let Some(text) = event["delta"]["text"].as_str()
                {
                    self.emit(text, events).await?;
                }
            }
            Some("assistant") => {
                if self.sent_bytes == 0
                    && frame["is_error"] != true
                    && frame["error"].is_null()
                    && let Some(text) = public_text(&frame["message"]["content"])
                {
                    self.fallback.push_str(
                        &text[..text.floor_char_boundary(
                            (MAX_STREAM_BYTES - self.fallback.len()).min(text.len()),
                        )],
                    );
                }
            }
            Some("result") => {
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
                self.result = Some(status);
            }
            _ => {}
        }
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
