mod projection;
mod transport;

use std::{path::Path, time::Duration};

use chrono::{DateTime, SecondsFormat};
use omuvo_agent_core::{Action, NativeSession, NativeSessionPage, NativeTurn, Profile};
use omuvo_protocol::{Id, TurnStatus, UtcTimestamp};
use serde_json::{Value, json};
use tokio::{process::Command, sync::mpsc};

pub use projection::{
    MAX_ITEM_TEXT_BYTES, project_interaction, project_item, project_item_with_status,
};
use transport::Transport;
pub use transport::{Error, Event, RequestId};

pub const AGENT_KIND: &str = "codex";
pub fn default_profile() -> Profile {
    Profile {
        id: Id::new(AGENT_KIND).expect("valid default profile ID"),
        agent_kind: AGENT_KIND,
        label: "Codex",
        actions: &[
            Action::ListHistory,
            Action::ReadHistory,
            Action::CreateSession,
            Action::ResumeSession,
            Action::StartTurn,
            Action::StopTurn,
            Action::Respond,
        ],
    }
}

#[derive(Clone)]
pub struct CodexAdapter {
    transport: Transport,
}

pub enum InteractionResponse {
    Approve,
    Deny,
    Cancel,
    Reject,
    Answers(std::collections::BTreeMap<String, Vec<String>>),
}

impl CodexAdapter {
    pub async fn spawn(
        executable: impl AsRef<Path>,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let mut command = Command::new(executable.as_ref());
        command.args(["app-server", "--listen", "stdio://"]);
        Self::connect(command, Duration::from_secs(30)).await
    }

    pub async fn connect(
        command: Command,
        timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let (transport, events) = Transport::spawn(command, timeout)?;
        let adapter = Self { transport };
        adapter
            .request(
                "initialize",
                json!({
                    "clientInfo": { "name": "omuvo", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "experimentalApi": true }
                }),
            )
            .await?;
        adapter
            .transport
            .send(json!({ "method": "initialized" }))
            .await?;
        Ok((adapter, events))
    }

    pub async fn list(
        &self,
        archived: bool,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<NativeSessionPage, Error> {
        let result = self.request(
            "thread/list",
            json!({ "archived": archived, "cursor": cursor, "limit": limit, "sortKey": "updated_at" }),
        )
        .await?;
        let sessions = result["data"]
            .as_array()
            .ok_or(Error::Unavailable)?
            .iter()
            .take(limit as usize)
            .map(|thread| native_session(thread).ok_or(Error::Unavailable))
            .collect::<Result<_, _>>()?;
        Ok(NativeSessionPage {
            sessions,
            next_cursor: field(&result, "nextCursor").map(str::to_owned),
        })
    }

    pub async fn read(&self, thread_id: &str, include_turns: bool) -> Result<Value, Error> {
        self.request(
            "thread/read",
            json!({ "threadId": thread_id, "includeTurns": include_turns }),
        )
        .await
    }

    pub async fn create(&self, cwd: &Path) -> Result<Option<NativeSession>, Error> {
        let result = self
            .request(
                "thread/start",
                json!({
                    "cwd": path(cwd)?, "sandbox": "read-only", "approvalPolicy": "on-request",
                    "config": { "thread_unload_delay_secs": 0 }
                }),
            )
            .await?;
        Ok(native_session(&result["thread"]))
    }

    pub async fn resume(
        &self,
        thread_id: &str,
        cwd: &Path,
    ) -> Result<Option<NativeSession>, Error> {
        let result = self
            .request(
                "thread/resume",
                json!({
                    "threadId": thread_id, "cwd": path(cwd)?, "excludeTurns": true,
                    "sandbox": "read-only", "approvalPolicy": "on-request",
                    "config": { "thread_unload_delay_secs": 0 }
                }),
            )
            .await?;
        Ok(native_session(&result["thread"]))
    }

    pub async fn release(&self, thread_id: &str) -> Result<bool, Error> {
        let result = self
            .request("thread/unsubscribe", json!({ "threadId": thread_id }))
            .await?;
        Ok(result["status"] == "notLoaded")
    }

    pub async fn is_loaded(&self, thread_id: &str) -> Result<bool, Error> {
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..16 {
            let result = self
                .request(
                    "thread/loaded/list",
                    json!({"cursor": cursor, "limit": 128}),
                )
                .await?;
            let threads = result
                .get("data")
                .and_then(Value::as_array)
                .ok_or(Error::Unavailable)?;
            for value in threads {
                let loaded = value
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .ok_or(Error::Unavailable)?;
                if loaded == thread_id {
                    return Ok(true);
                }
            }
            match result.get("nextCursor") {
                Some(Value::Null) => return Ok(false),
                Some(Value::String(next)) if !next.is_empty() && seen.insert(next.clone()) => {
                    cursor = Some(next.clone())
                }
                _ => return Err(Error::Unavailable),
            }
        }
        Err(Error::Unavailable)
    }

    pub async fn start_turn(
        &self,
        thread_id: &str,
        text: &str,
    ) -> Result<Option<NativeTurn>, Error> {
        let result = self.request(
            "turn/start",
            json!({ "threadId": thread_id, "input": [{ "type": "text", "text": text, "text_elements": [] }] }),
        )
        .await?;
        let turn = &result["turn"];
        Ok(field(turn, "id").map(|id| NativeTurn {
            id: id.to_owned(),
            status: turn_status(turn),
        }))
    }

    pub async fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<(), Error> {
        self.request(
            "turn/interrupt",
            json!({ "threadId": thread_id, "turnId": turn_id }),
        )
        .await?;
        Ok(())
    }

    pub async fn respond(
        &self,
        id: &RequestId,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        self.transport.respond(id, response).await
    }

    async fn request(&self, method: &'static str, params: Value) -> Result<Value, Error> {
        self.transport.request(method, params).await
    }
}

pub fn native_session(thread: &Value) -> Option<NativeSession> {
    Some(NativeSession {
        id: field(thread, "id")?.to_owned(),
        directory: field(thread, "cwd").map(Into::into),
        title: field(thread, "name")
            .or_else(|| field(thread, "preview"))
            .map(str::to_owned),
        created_at: timestamp(thread.get("createdAt")),
        updated_at: timestamp(thread.get("updatedAt")),
    })
}

pub fn field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().filter(|value| !value.is_empty())
}

pub fn turn_status(turn: &Value) -> Option<TurnStatus> {
    Some(match field(turn, "status")? {
        "inProgress" => TurnStatus::Running,
        "completed" => TurnStatus::Completed,
        "interrupted" => TurnStatus::Stopped,
        "failed" => TurnStatus::Failed,
        _ => TurnStatus::Unknown,
    })
}

fn timestamp(value: Option<&Value>) -> Option<UtcTimestamp> {
    let date = DateTime::from_timestamp(value?.as_i64()?, 0)?;
    UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
}

fn path(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .filter(|_| path.is_absolute())
        .ok_or(Error::InvalidRequest)
}
