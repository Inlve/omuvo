mod projection;
mod transport;

use std::{path::Path, time::Duration};

use omuvo_protocol::Method;
use serde_json::{Value, json};
use tokio::{process::Command, sync::mpsc};

pub use projection::{
    MAX_ITEM_TEXT_BYTES, project_interaction, project_item, project_item_with_status,
};
use transport::Transport;
pub use transport::{Error, Event, RequestId};

pub const AGENT_KIND: &str = "codex";
pub const IMPLEMENTED_METHODS: &[Method] = &[];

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
    ) -> Result<Value, Error> {
        self.request(
            "thread/list",
            json!({ "archived": archived, "cursor": cursor, "limit": limit, "sortKey": "updated_at" }),
        )
        .await
    }

    pub async fn read(&self, thread_id: &str, include_turns: bool) -> Result<Value, Error> {
        self.request(
            "thread/read",
            json!({ "threadId": thread_id, "includeTurns": include_turns }),
        )
        .await
    }

    pub async fn create(&self, cwd: &Path) -> Result<Value, Error> {
        self.request(
            "thread/start",
            json!({
                "cwd": path(cwd)?, "sandbox": "read-only", "approvalPolicy": "on-request",
                "config": { "thread_unload_delay_secs": 0 }
            }),
        )
        .await
    }

    pub async fn resume(&self, thread_id: &str, cwd: &Path) -> Result<Value, Error> {
        self.request(
            "thread/resume",
            json!({
                "threadId": thread_id, "cwd": path(cwd)?, "excludeTurns": true,
                "sandbox": "read-only", "approvalPolicy": "on-request",
                "config": { "thread_unload_delay_secs": 0 }
            }),
        )
        .await
    }

    pub async fn release(&self, thread_id: &str) -> Result<Value, Error> {
        self.request("thread/unsubscribe", json!({ "threadId": thread_id }))
            .await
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

    pub async fn start_turn(&self, thread_id: &str, text: &str) -> Result<Value, Error> {
        self.request(
            "turn/start",
            json!({ "threadId": thread_id, "input": [{ "type": "text", "text": text, "text_elements": [] }] }),
        )
        .await
    }

    pub async fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<Value, Error> {
        self.request(
            "turn/interrupt",
            json!({ "threadId": thread_id, "turnId": turn_id }),
        )
        .await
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

fn path(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .filter(|_| path.is_absolute())
        .ok_or(Error::InvalidRequest)
}
