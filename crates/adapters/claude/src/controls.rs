use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[cfg(unix)]
use std::{io::Write, path::Component};

use omuvo_agent_core::{
    Event, InteractionHandle, InteractionResolution, InteractionResponse, ToolHistory, TurnIdentity,
};
use omuvo_protocol::{ApprovalDecision, Id, Interaction, TextStatus, TimelineItem};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::Error;

#[cfg(all(test, unix))]
mod tests;

pub(crate) const CLI_VERSION: &str = "2.1.352 (Claude Code)";
pub(crate) const SETTINGS: &str = r#"{"permissions":{"ask":["Read"]}}"#;
#[cfg(unix)]
const MAX_FILE: u64 = 128 * 1024;
const MAX_REQUESTS: usize = 32;

pub(crate) struct Controls {
    #[cfg(unix)]
    workspace: PathBuf,
    #[cfg(unix)]
    root: fs::File,
    #[cfg(unix)]
    temporary: PathBuf,
    pending: Mutex<HashMap<InteractionHandle, oneshot::Sender<bool>>>,
}

impl Controls {
    pub(crate) fn from_environment(workspace: &Path) -> Result<Option<Arc<Self>>, Error> {
        env::var_os("OMUVO_CLAUDE_CONTROLS")
            .map(|config| {
                if env::var_os("ANTHROPIC_BASE_URL")
                    .is_none_or(|endpoint| !valid_endpoint(&endpoint))
                {
                    return Err(Error::Unavailable);
                }
                Self::load(Path::new(&config), workspace).map(Arc::new)
            })
            .transpose()
    }

    fn load(config: &Path, workspace: &Path) -> Result<Self, Error> {
        if !config.is_absolute() || !config.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(Error::Unavailable);
        }
        let file = fs::File::open(config).map_err(|_| Error::Unavailable)?;
        let mut bytes = Vec::new();
        file.take(4097)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Unavailable)?;
        if bytes.len() > 4096
            || serde_json::from_slice::<Value>(&bytes).ok() != Some(json!({"read": true}))
        {
            return Err(Error::Unavailable);
        }
        Self::pin(workspace)
    }

    pub(crate) fn respond(
        &self,
        handle: &InteractionHandle,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        let approve = match response {
            InteractionResponse::Approve => true,
            InteractionResponse::Deny
            | InteractionResponse::Cancel
            | InteractionResponse::Reject => false,
            InteractionResponse::Answers(_) => return Err(Error::InvalidRequest),
        };
        self.pending
            .lock()
            .map_err(|_| Error::Unavailable)?
            .remove(handle)
            .ok_or(Error::Missing)?
            .send(approve)
            .map_err(|_| Error::Missing)
    }

    #[cfg(unix)]
    fn pin(workspace: &Path) -> Result<Self, Error> {
        use rustix::fs::{Mode, OFlags, open};
        use std::os::unix::fs::MetadataExt;

        let root = open(
            workspace,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| Error::Unavailable)?
        .into();
        let temporary = env::temp_dir()
            .canonicalize()
            .map_err(|_| Error::Unavailable)?;
        let owner = rustix::process::geteuid().as_raw();
        if temporary.starts_with(workspace)
            || temporary.ancestors().any(|path| {
                !path.symlink_metadata().is_ok_and(|meta| {
                    meta.is_dir()
                        && (meta.uid() == 0 || meta.uid() == owner)
                        && (meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0)
                })
            })
        {
            return Err(Error::Unavailable);
        }
        Ok(Self {
            workspace: workspace.into(),
            root,
            temporary,
            pending: Mutex::default(),
        })
    }

    #[cfg(not(unix))]
    fn pin(_: &Path) -> Result<Self, Error> {
        Err(Error::Unsupported)
    }

    #[cfg(unix)]
    fn target(&self, cwd: &Path, input: &Value) -> Option<Target> {
        let input = input.as_object()?;
        if input.len() != 1 {
            return None;
        }
        let path = Path::new(input.get("file_path")?.as_str()?);
        if !path.is_absolute() {
            return None;
        }
        let label = path.strip_prefix(cwd).ok()?.to_str()?;
        if label.is_empty() || label.len() > 200 || !safe_path(Path::new(label)) {
            return None;
        }
        let relative = path.strip_prefix(&self.workspace).ok()?;
        if !safe_path(relative) {
            return None;
        }
        let opened = self.open_file(relative)?;
        Some(Target {
            relative: relative.into(),
            label: label.into(),
            opened,
        })
    }

    #[cfg(not(unix))]
    fn target(&self, _: &Path, _: &Value) -> Option<Target> {
        None
    }

    #[cfg(unix)]
    fn open_file(&self, path: &Path) -> Option<Opened> {
        use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
        use std::os::unix::fs::MetadataExt;

        let mut components = path.components().peekable();
        let mut directory = self.root.try_clone().ok()?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        while let Some(Component::Normal(name)) = components.next() {
            if components.peek().is_some() {
                directory = openat(&directory, name, flags | OFlags::DIRECTORY, Mode::empty())
                    .ok()?
                    .into();
                continue;
            }
            let entry = statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
            if FileType::from_raw_mode(entry.st_mode) != FileType::RegularFile
                || entry.st_nlink != 1
            {
                return None;
            }
            let file = fs::File::from(openat(&directory, name, flags, Mode::empty()).ok()?);
            let meta = file.metadata().ok()?;
            return (meta.is_file() && meta.nlink() == 1 && meta.len() <= MAX_FILE).then_some(
                Opened {
                    file,
                    identity: (meta.dev(), meta.ino()),
                },
            );
        }
        None
    }

    #[cfg(unix)]
    fn snapshot(&self, target: &Target) -> Option<Snapshot> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

        let mut source = self.open_file(&target.relative)?;
        if source.identity != target.opened.identity {
            return None;
        }
        let mut bytes = Vec::new();
        (&mut source.file)
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_FILE
            || source.file.metadata().ok()?.nlink() != 1
            || std::str::from_utf8(&bytes)
                .ok()?
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            || self.open_file(&target.relative)?.identity != source.identity
        {
            return None;
        }
        let directory = self
            .temporary
            .join(format!("omuvo-claude-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&directory).ok()?;
        let snapshot = Snapshot { directory };
        let mut destination = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(snapshot.path())
            .ok()?;
        destination.write_all(&bytes).ok()?;
        Some(snapshot)
    }

    #[cfg(not(unix))]
    fn snapshot(&self, _: &Target) -> Option<Snapshot> {
        None
    }
}

fn valid_endpoint(value: &std::ffi::OsStr) -> bool {
    let Some(endpoint) = value.to_str() else {
        return false;
    };
    if endpoint.is_empty()
        || endpoint.trim() != endpoint
        || endpoint
            .chars()
            .any(|ch| ch.is_ascii_control() || ch.is_whitespace())
    {
        return false;
    }
    let Some(rest) = endpoint
        .strip_prefix("http://")
        .or_else(|| endpoint.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty()
}

#[cfg(unix)]
fn safe_path(path: &Path) -> bool {
    path.components().all(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        let Some(name) = name.to_str() else {
            return false;
        };
        let lowercase = name.to_ascii_lowercase();
        !name.is_empty()
            && !name.starts_with('.')
            && !name
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':' | '\0'))
            && ![
                "secret",
                "password",
                "credential",
                "token",
                "private_key",
                "api_key",
                "api-key",
                "apikey",
            ]
            .iter()
            .any(|pattern| lowercase.contains(pattern))
            && ![".pem", ".key", ".p12", ".pfx", ".kdbx", ".jks"]
                .iter()
                .any(|extension| lowercase.ends_with(extension))
            && !matches!(
                lowercase.as_str(),
                "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa"
            )
    })
}

#[cfg(unix)]
struct Opened {
    file: fs::File,
    identity: (u64, u64),
}

struct Target {
    #[cfg(unix)]
    relative: PathBuf,
    label: String,
    #[cfg(unix)]
    opened: Opened,
}

struct Snapshot {
    directory: PathBuf,
}

impl Snapshot {
    fn path(&self) -> PathBuf {
        self.directory.join("approved.txt")
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
        let _ = fs::remove_dir(&self.directory);
    }
}

struct Approval {
    controls: Arc<Controls>,
    handle: InteractionHandle,
    request_id: String,
    tool_id: String,
    target: Target,
    answer: Option<oneshot::Receiver<bool>>,
    decision: Option<Decision>,
}

struct Decision {
    allowed: bool,
    honored: bool,
}

impl Drop for Approval {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.controls.pending.lock() {
            pending.remove(&self.handle);
        }
    }
}

pub(crate) struct TurnControls {
    controls: Arc<Controls>,
    cwd: PathBuf,
    seen_requests: HashSet<String>,
    seen_tools: HashSet<String>,
    answered: HashMap<String, Option<String>>,
    follow_up: bool,
    approval: Option<Approval>,
    snapshots: Vec<Snapshot>,
}

impl TurnControls {
    pub(crate) fn new(controls: Arc<Controls>, cwd: &Path) -> Self {
        Self {
            controls,
            cwd: cwd.into(),
            seen_requests: HashSet::new(),
            seen_tools: HashSet::new(),
            answered: HashMap::new(),
            follow_up: false,
            approval: None,
            snapshots: Vec::new(),
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.approval.is_some()
    }

    pub(crate) fn awaiting_decision(&self) -> bool {
        self.approval
            .as_ref()
            .is_some_and(|approval| approval.answer.is_some())
    }

    pub(crate) fn take_follow_up(&mut self) -> bool {
        std::mem::take(&mut self.follow_up)
    }

    pub(crate) async fn next_answer(&mut self) -> bool {
        match self
            .approval
            .as_mut()
            .and_then(|approval| approval.answer.as_mut())
        {
            Some(answer) => answer.await.unwrap_or(false),
            None => std::future::pending().await,
        }
    }

    pub(crate) async fn apply(
        &mut self,
        frame: &Value,
        session: &str,
        turn: &TurnIdentity,
        events: &mpsc::Sender<Event>,
    ) -> Result<Option<Value>, Error> {
        match frame["type"].as_str() {
            Some("control_request") => self.request(frame, session, turn, events).await,
            Some("control_cancel_request") => {
                if self.approval.as_ref().is_some_and(|approval| {
                    frame["request_id"].as_str() == Some(&approval.request_id)
                }) {
                    self.settle(session, turn, events, None).await?;
                }
                Ok(None)
            }
            Some("user")
                if frame["session_id"].as_str() == Some(session)
                    && frame["parent_tool_use_id"].is_null() =>
            {
                if let Some(content) = frame["message"]["content"].as_array() {
                    for item in content.iter().filter(|item| item["type"] == "tool_result") {
                        let Some(tool_id) = opaque(&item["tool_use_id"]) else {
                            continue;
                        };
                        let current = self
                            .approval
                            .as_ref()
                            .is_some_and(|approval| approval.tool_id == tool_id);
                        let Some(denied_read_turn) = self.answered.remove(tool_id) else {
                            if current {
                                return Err(Error::OutcomeUnknown);
                            }
                            continue;
                        };
                        let is_error = match item.get("is_error") {
                            Some(Value::Bool(value)) => *value,
                            None => false,
                            _ => return Err(Error::OutcomeUnknown),
                        };
                        self.follow_up = true;
                        if current {
                            self.settle(session, turn, events, Some(is_error)).await?;
                        } else if is_error
                            && denied_read_turn.as_deref() == Some(turn.native_id.as_str())
                        {
                            emit_read(events, session, turn, tool_id, TextStatus::Failed).await?;
                        }
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    async fn request(
        &mut self,
        frame: &Value,
        session: &str,
        turn: &TurnIdentity,
        events: &mpsc::Sender<Event>,
    ) -> Result<Option<Value>, Error> {
        let request_id = opaque(&frame["request_id"]).ok_or(Error::OutcomeUnknown)?;
        if self.seen_requests.len() >= MAX_REQUESTS || !self.seen_requests.insert(request_id.into())
        {
            return Err(Error::OutcomeUnknown);
        }
        let request = &frame["request"];
        let Some(tool_id) = opaque(&request["tool_use_id"]) else {
            return Ok(Some(denial(request_id)));
        };
        if !self.seen_tools.insert(tool_id.into()) {
            return Err(Error::OutcomeUnknown);
        }
        let read_request = request["subtype"] == "can_use_tool" && request["tool_name"] == "Read";
        let eligible = self.approval.is_none()
            && read_request
            && request["decision_reason_type"] == "rule"
            && request["decision_reason_rule_source"] == "flagSettings"
            && request["server_policy_ask_only"] == false;
        let Some(target) = eligible
            .then(|| self.controls.target(&self.cwd, &request["input"]))
            .flatten()
        else {
            self.answered
                .insert(tool_id.into(), read_request.then(|| turn.native_id.clone()));
            return Ok(Some(denial(request_id)));
        };
        let id = Id::new(Uuid::new_v4().to_string()).expect("UUID approval ID");
        let handle = InteractionHandle::new(id.as_str().into());
        let (send, answer) = oneshot::channel();
        self.controls
            .pending
            .lock()
            .map_err(|_| Error::Unavailable)?
            .insert(handle.clone(), send);
        let public_turn = turn.public_hint.clone().ok_or(Error::OutcomeUnknown)?;
        let approval = Approval {
            controls: self.controls.clone(),
            handle: handle.clone(),
            request_id: request_id.into(),
            tool_id: tool_id.into(),
            target,
            answer: Some(answer),
            decision: None,
        };
        let label = approval.target.label.clone();
        self.approval = Some(approval);
        emit_read(events, session, turn, tool_id, TextStatus::Streaming).await?;
        events
            .send(Event::InteractionRequested {
                session_id: session.into(),
                turn: turn.clone(),
                handle,
                projection: Interaction::Approval {
                    interaction_id: id,
                    turn_id: public_turn,
                    title: "Read workspace file".into(),
                    reason: Some(label),
                    expires_at: None,
                    allowed_decisions: vec![
                        ApprovalDecision::AcceptOnce,
                        ApprovalDecision::Decline,
                        ApprovalDecision::Cancel,
                    ],
                },
            })
            .await
            .map_err(|_| Error::Unavailable)?;
        Ok(None)
    }

    pub(crate) fn decide(&mut self, approve: bool) -> Result<Value, Error> {
        let approval = self.approval.as_mut().ok_or(Error::OutcomeUnknown)?;
        approval.answer.take().ok_or(Error::OutcomeUnknown)?;
        self.answered.insert(approval.tool_id.clone(), None);
        let snapshot = approve
            .then(|| self.controls.snapshot(&approval.target))
            .flatten();
        approval.decision = Some(Decision {
            allowed: snapshot.is_some(),
            honored: !approve || snapshot.is_some(),
        });
        let Some(snapshot) = snapshot else {
            return Ok(denial(&approval.request_id));
        };
        let path = snapshot.path();
        self.snapshots.push(snapshot);
        Ok(response(
            &approval.request_id,
            json!({"behavior": "allow", "updatedInput": {"file_path": path}}),
        ))
    }

    pub(crate) async fn settle(
        &mut self,
        session: &str,
        turn: &TurnIdentity,
        events: &mpsc::Sender<Event>,
        evidence: Option<bool>,
    ) -> Result<(), Error> {
        let Some(approval) = self.approval.take() else {
            return Ok(());
        };
        let resolution = match approval.decision {
            Some(Decision {
                honored: true,
                allowed,
            }) if evidence.is_some_and(|is_error| allowed || is_error) => {
                InteractionResolution::Responded
            }
            Some(Decision { honored: true, .. }) => InteractionResolution::Unknown,
            _ => InteractionResolution::Withdrawn,
        };
        let status = match (resolution, evidence) {
            (InteractionResolution::Responded, Some(false)) => TextStatus::Completed,
            (_, Some(true)) => TextStatus::Failed,
            _ => TextStatus::Unknown,
        };
        emit_read(events, session, turn, &approval.tool_id, status).await?;
        events
            .send(Event::InteractionResolved {
                session_id: session.into(),
                handle: approval.handle.clone(),
                resolution,
            })
            .await
            .map_err(|_| Error::Unavailable)
    }
}

fn opaque(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 160
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_:-".contains(&byte))
    })
}

fn denial(request: &str) -> Value {
    response(
        request,
        json!({"behavior": "deny", "message": "This workspace read was not approved."}),
    )
}

fn response(request: &str, decision: Value) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": request, "response": decision}})
}

async fn emit_read(
    events: &mpsc::Sender<Event>,
    session: &str,
    turn: &TurnIdentity,
    tool_id: &str,
    status: TextStatus,
) -> Result<(), Error> {
    let public_turn = turn.public_hint.as_ref().ok_or(Error::OutcomeUnknown)?;
    let mut history = ToolHistory::default();
    history.started(tool_id, "Read");
    if let Some(mut item) = history.items("claude-history-tool", public_turn).next()
        && let TimelineItem::Tool {
            status: projected, ..
        } = &mut item.projection
    {
        *projected = status;
        events
            .send(Event::Item {
                session_id: session.into(),
                turn: turn.clone(),
                item,
            })
            .await
            .map_err(|_| Error::Unavailable)?;
    }
    Ok(())
}
