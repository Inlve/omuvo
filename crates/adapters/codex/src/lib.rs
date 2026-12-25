mod events;
mod models;
mod projection;
mod transport;

use std::{path::Path, time::Duration};

use chrono::{DateTime, SecondsFormat};
use omuvo_agent_core::{
    Action, AdapterCapabilities, Event, InteractionHandle, InteractionResponse, NativeError,
    NativeHistory, NativeSession, NativeSessionPage, Profile, StartOutcome, TurnInput,
    reported_model,
};
use omuvo_protocol::{Id, TurnStatus, UtcTimestamp};
use serde_json::{Value, json};
use tokio::{process::Command, sync::mpsc};

use projection::project_interaction;
use transport::{Error, Transport};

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
            Action::StartImage,
            Action::StopTurn,
            Action::Respond,
        ],
    }
}

#[derive(Clone)]
pub struct CodexAdapter {
    transport: Transport,
    features: NativeFeatures,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct NativeFeatures {
    inline_images: bool,
    model_overrides: bool,
}

impl NativeFeatures {
    fn from_handshake(initialized: &Value) -> Self {
        match field(initialized, "userAgent")
            .and_then(|agent| agent.split_ascii_whitespace().next())
        {
            Some("omuvo/0.172.0") => Self {
                inline_images: true,
                model_overrides: true,
            },
            _ => Self::default(),
        }
    }
}

impl CodexAdapter {
    pub async fn spawn(
        executable: impl AsRef<Path>,
    ) -> Result<(Self, mpsc::Receiver<Event>), NativeError> {
        let mut command = Command::new(executable.as_ref());
        command.args(["app-server", "--listen", "stdio://"]);
        scrub_omuvo_env(&mut command, std::env::vars_os());
        Self::connect(command, Duration::from_secs(30)).await
    }

    async fn connect(
        command: Command,
        timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<Event>), NativeError> {
        let (transport, events) = Transport::spawn(command, timeout)?;
        let initialized = transport
            .request(
                "initialize",
                json!({
                    "clientInfo": { "name": "omuvo", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "experimentalApi": true }
                }),
            )
            .await?;
        let adapter = Self {
            transport,
            features: NativeFeatures::from_handshake(&initialized),
        };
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
    ) -> Result<NativeSessionPage, NativeError> {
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

    pub async fn read(&self, thread_id: &str) -> Result<NativeHistory, NativeError> {
        self.read_history(thread_id, false).await
    }

    pub async fn read_for_paging(&self, thread_id: &str) -> Result<NativeHistory, NativeError> {
        self.read_history(thread_id, true).await
    }

    async fn read_history(
        &self,
        thread_id: &str,
        paging: bool,
    ) -> Result<NativeHistory, NativeError> {
        let result = match self.read_thread(thread_id, true).await {
            Err(Error::NativeRejected { .. }) if !paging => {
                self.read_thread(thread_id, false).await?
            }
            result => result?,
        };
        events::history(&result["thread"], thread_id, paging).ok_or(NativeError::Missing)
    }

    async fn read_thread(&self, thread_id: &str, include_turns: bool) -> Result<Value, Error> {
        self.request(
            "thread/read",
            json!({ "threadId": thread_id, "includeTurns": include_turns }),
        )
        .await
    }

    pub async fn create(&self, cwd: &Path) -> Result<Option<NativeSession>, NativeError> {
        let result = self
            .request(
                "thread/start",
                json!({
                    "cwd": path(cwd)?, "sandbox": "read-only", "approvalPolicy": "on-request",
                    "config": { "thread_unload_delay_secs": 0 }
                }),
            )
            .await?;
        Ok(native_loaded_session(&result))
    }

    pub async fn resume(
        &self,
        thread_id: &str,
        cwd: &Path,
    ) -> Result<Option<NativeSession>, NativeError> {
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
        Ok(native_loaded_session(&result))
    }

    pub async fn release(&self, thread_id: &str) -> Result<bool, NativeError> {
        let result = self
            .request("thread/unsubscribe", json!({ "threadId": thread_id }))
            .await?;
        Ok(result["status"] == "notLoaded")
    }

    pub async fn is_loaded(&self, thread_id: &str) -> Result<bool, NativeError> {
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
                _ => return Err(NativeError::Unavailable),
            }
        }
        Err(NativeError::Unavailable)
    }

    pub async fn start_turn(
        &self,
        thread_id: &str,
        public_turn: &Id,
        prompt: &TurnInput,
    ) -> Result<StartOutcome, NativeError> {
        let mut input = vec![json!({ "type": "text", "text": prompt.text, "text_elements": [] })];
        if let Some(encoded) = &prompt.png_base64 {
            if !self.supports_images() {
                return Err(NativeError::Unsupported);
            }
            input.push(
                json!({ "type": "image", "url": format!("data:image/png;base64,{encoded}") }),
            );
        }
        let mut params = json!({ "threadId": thread_id, "input": input });
        if let Some(model) = &prompt.model {
            if !self.features.model_overrides {
                return Err(NativeError::Unsupported);
            }
            params["model"] = json!(model);
        }
        if let Some(effort) = &prompt.effort {
            params["effort"] = json!(effort);
        }
        let result = self
            .transport
            .request_start("turn/start", params, thread_id, public_turn)
            .await?;
        native_id(&result["turn"], "id").ok_or(NativeError::OutcomeUnknown)?;
        Ok(StartOutcome::Reported)
    }

    pub async fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<(), NativeError> {
        self.request(
            "turn/interrupt",
            json!({ "threadId": thread_id, "turnId": turn_id }),
        )
        .await?;
        Ok(())
    }

    pub async fn respond(
        &self,
        handle: &InteractionHandle,
        response: InteractionResponse,
    ) -> Result<(), NativeError> {
        Ok(self.transport.respond(handle, response).await?)
    }

    async fn request(&self, method: &'static str, params: Value) -> Result<Value, Error> {
        self.transport.request(method, params).await
    }
}

fn native_session(thread: &Value) -> Option<NativeSession> {
    Some(NativeSession {
        id: native_id(thread, "id")?.to_owned(),
        directory: field(thread, "cwd").map(Into::into),
        title: field(thread, "name")
            .or_else(|| field(thread, "preview"))
            .map(str::to_owned),
        created_at: timestamp(thread.get("createdAt")),
        updated_at: timestamp(thread.get("updatedAt")),
        model: field(thread, "model").and_then(reported_model),
    })
}

fn native_loaded_session(response: &Value) -> Option<NativeSession> {
    let mut session = native_session(&response["thread"])?;
    if let Some(model) = field(response, "model").and_then(reported_model) {
        session.model = Some(model);
    }
    Some(session)
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().filter(|value| !value.is_empty())
}

fn native_id<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    field(value, name).filter(|value| value.len() <= 1024)
}

fn turn_status(turn: &Value) -> Option<TurnStatus> {
    Some(match field(turn, "status")? {
        "inProgress" => TurnStatus::Running,
        "completed" => TurnStatus::Completed,
        "interrupted" => TurnStatus::Stopped,
        "failed" => TurnStatus::Failed,
        _ => TurnStatus::Unknown,
    })
}

impl From<Error> for NativeError {
    fn from(error: Error) -> Self {
        match error {
            Error::Busy | Error::HistoryTooLarge => Self::Capacity,
            Error::InvalidRequest => Self::InvalidRequest,
            Error::NativeRejected { code: -32601 } => Self::Unsupported,
            Error::OutcomeUnknown => Self::OutcomeUnknown,
            _ => Self::Unavailable,
        }
    }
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

fn scrub_omuvo_env(
    command: &mut Command,
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) {
    for (key, _) in vars {
        let name = key.to_string_lossy();
        if name
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("omuvo_"))
            && !matches!(
                name.as_ref(),
                "OMUVO_OLLAMA_WORKSPACE"
                    | "OMUVO_OLLAMA_MODEL"
                    | "OMUVO_TEST_IMAGE_AGENT"
                    | "OMUVO_TEST_IMAGE_FIXTURE"
            )
        {
            command.env_remove(key);
        }
    }
}

#[cfg(test)]
mod env_tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn scrubs_omuvo_vars_except_ollama_and_fixture_overrides() {
        let mut cmd = Command::new("codex");
        scrub_omuvo_env(
            &mut cmd,
            [
                (OsString::from("OMUVO_URL"), OsString::from("http://x")),
                (
                    OsString::from("OMUVO_CLAUDE_CONTROLS"),
                    OsString::from("/tmp/c"),
                ),
                (
                    OsString::from("OMUVO_OLLAMA_WORKSPACE"),
                    OsString::from("/tmp/ws"),
                ),
                (
                    OsString::from("OMUVO_OLLAMA_MODEL"),
                    OsString::from("local-model"),
                ),
                (
                    OsString::from("OMUVO_TEST_IMAGE_AGENT"),
                    OsString::from("omuvo/0.172.0 (fixture)"),
                ),
                (
                    OsString::from("OMUVO_TEST_IMAGE_FIXTURE"),
                    OsString::from("png"),
                ),
                (OsString::from("PATH"), OsString::from("/usr/bin")),
            ],
        );
        let removed: Vec<_> = cmd
            .as_std()
            .get_envs()
            .filter(|&(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert_eq!(removed, vec!["OMUVO_CLAUDE_CONTROLS", "OMUVO_URL"]);
    }
}
