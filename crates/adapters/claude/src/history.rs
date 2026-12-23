use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use chrono::{DateTime, SecondsFormat};
use omuvo_agent_core::{
    ItemKey, NativeHistory, NativeHistoryTurn, NativeItem, NativeSession, NativeSessionPage,
    ToolHistory, reported_model,
};
use omuvo_protocol::{Earlier, Id, TextStatus, TimelineItem, TurnStatus, UtcTimestamp};
use serde_json::Value;
use uuid::Uuid;

use crate::{Error, SessionCursor, parse_id, turn_identity};

const MAX_PROJECTS: usize = 256;
const MAX_DIRECTORY_ENTRIES: usize = 24_000;
const MAX_SESSIONS: usize = 2048;
const PREVIEW_BYTES: u64 = 64 * 1024;
const HISTORY_BYTES: u64 = 4 * 1024 * 1024;
const HISTORY_TURNS: usize = 64;
const TEXT_BYTES: usize = 8 * 1024;

struct HistoryTurn {
    id: Uuid,
    user: String,
    assistant: Option<String>,
    model: Option<Id>,
    tools: ToolHistory,
    status: TurnStatus,
    allows_text_continuation: bool,
}

enum ToolChange {
    Started(String, String),
    Finished(String, bool),
}

struct HistoryLink {
    parent: Option<Uuid>,
    tools: Vec<ToolChange>,
    assistant: Option<String>,
    model: Option<Id>,
    status: Option<TurnStatus>,
}

#[derive(Default)]
struct TranscriptBranch {
    links: HashMap<Uuid, HistoryLink>,
    leaf: Option<Uuid>,
}

impl TranscriptBranch {
    fn finish(&mut self, turn: Option<&mut HistoryTurn>, continuation: Option<Uuid>) {
        let Some(turn) = turn else { return };
        let mut leaf = continuation.or(self.leaf);
        let mut path = Vec::new();
        while let Some(link) = leaf.and_then(|entry| self.links.remove(&entry)) {
            leaf = link.parent;
            path.push(link);
        }
        for link in path.into_iter().rev() {
            for change in link.tools {
                match change {
                    ToolChange::Started(id, name) => turn.tools.started(&id, &name),
                    ToolChange::Finished(id, failed) => turn.tools.finished(&id, failed),
                }
            }
            if let Some(text) = link.assistant {
                append_text(turn.assistant.get_or_insert_with(String::new), &text);
            }
            if link.model.is_some() {
                turn.model = link.model;
            }
            if let Some(status) = link.status {
                turn.status = status;
            }
        }
        self.links.clear();
        self.leaf = None;
    }
}

#[derive(Clone)]
pub(crate) struct Directory {
    pub config: PathBuf,
    pub workspace: PathBuf,
}

pub(crate) struct Record {
    pub session: NativeSession,
    cursor: SessionCursor,
    file: File,
}

impl Directory {
    pub fn new(config: &Path, workspace: &Path) -> Result<Self, Error> {
        let workspace = workspace
            .canonicalize()
            .ok()
            .filter(|path| path.is_dir())
            .ok_or(Error::InvalidRequest)?;
        Ok(Self {
            config: config.to_path_buf(),
            workspace,
        })
    }

    pub fn workspace_path(&self, path: &Path) -> Result<PathBuf, Error> {
        path.canonicalize()
            .ok()
            .filter(|path| path.starts_with(&self.workspace) && path.is_dir())
            .ok_or(Error::InvalidRequest)
    }

    pub fn list(
        &self,
        archived: bool,
        cursor: Option<SessionCursor>,
        limit: u32,
    ) -> Result<NativeSessionPage, Error> {
        if !(1..=128).contains(&limit) {
            return Err(Error::InvalidRequest);
        }
        if archived {
            return Ok(NativeSessionPage {
                sessions: Vec::new(),
                next_cursor: None,
            });
        }
        let mut candidates = Vec::new();
        for project in self.projects()? {
            let entries = fs::read_dir(project).map_err(|_| Error::Unavailable)?;
            for entry in entries.take(MAX_DIRECTORY_ENTRIES) {
                let Ok(entry) = entry else { continue };
                let path = entry.path();
                let Some(id) = transcript_id(&path) else {
                    continue;
                };
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                let cursor = SessionCursor {
                    modified: modified(&metadata),
                    id,
                };
                candidates.push((cursor, path));
                if candidates.len() > MAX_DIRECTORY_ENTRIES {
                    return Err(Error::Unavailable);
                }
            }
        }
        candidates.sort_unstable_by(|left, right| right.0.cmp(&left.0));
        let mut seen = HashSet::new();
        let mut records = Vec::new();
        for (candidate, path) in candidates.into_iter().take(MAX_SESSIONS) {
            if cursor.is_some_and(|cursor| candidate >= cursor) || seen.contains(&candidate.id) {
                continue;
            }
            if let Ok(mut record) = self.record(&path, candidate.id) {
                record.cursor = candidate;
                seen.insert(candidate.id);
                records.push(record);
                if records.len() > limit as usize {
                    break;
                }
            }
        }
        let next_cursor =
            (records.len() > limit as usize).then(|| records[limit as usize - 1].cursor.encode());
        Ok(NativeSessionPage {
            sessions: records
                .into_iter()
                .take(limit as usize)
                .map(|record| record.session)
                .collect(),
            next_cursor,
        })
    }

    pub fn locate(&self, id: Uuid) -> Result<Record, Error> {
        let name = format!("{id}.jsonl");
        let mut found = None;
        for project in self.projects()? {
            match self.record(&project.join(&name), id) {
                Ok(_) if found.is_some() => return Err(Error::Unavailable),
                Ok(record) => found = Some(record),
                Err(Error::Missing) => {}
                Err(error) => return Err(error),
            }
        }
        found.ok_or(Error::Missing)
    }

    pub fn read(&self, id: Uuid) -> Result<NativeHistory, Error> {
        let Record {
            session,
            file,
            cursor: _,
        } = self.locate(id)?;
        let (turns, earlier) = transcript(file, id)?;
        Ok(NativeHistory {
            session,
            turns: turns.into_iter().map(HistoryTurn::project).collect(),
            earlier: if earlier {
                Earlier::Omitted
            } else {
                Earlier::None
            },
        })
    }

    fn projects(&self) -> Result<Vec<PathBuf>, Error> {
        let projects = self.config.join("projects");
        match fs::symlink_metadata(&projects) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(Error::Unavailable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(Error::Unavailable),
        }
        let prefix = project_key(&self.workspace);
        let entries = fs::read_dir(projects).map_err(|_| Error::Unavailable)?;
        let mut matching = Vec::new();
        for entry in entries.take(MAX_DIRECTORY_ENTRIES) {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name
                .strip_prefix(&prefix)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('-'))
                || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                continue;
            }
            matching.push(entry.path());
            if matching.len() > MAX_PROJECTS {
                return Err(Error::Unavailable);
            }
        }
        Ok(matching)
    }

    fn record(&self, path: &Path, id: Uuid) -> Result<Record, Error> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => return Err(Error::Unavailable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Error::Missing),
            Err(_) => return Err(Error::Unavailable),
        };
        let mut file = File::open(path).map_err(|_| Error::Unavailable)?;
        let mut reader = BufReader::new((&mut file).take(PREVIEW_BYTES));
        let mut line = Vec::new();
        let mut directory = None;
        let mut title = None;
        let mut created_at = None;
        while next_record(&mut reader, &mut line)? {
            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if !belongs_to(&value, id) || value["isMeta"] == true {
                continue;
            }
            if directory.is_none() {
                let Some(cwd) = value["cwd"].as_str() else {
                    continue;
                };
                directory = Some(
                    self.workspace_path(Path::new(cwd))
                        .map_err(|_| Error::Missing)?,
                );
                created_at = value["timestamp"].as_str().and_then(timestamp);
            }
            if value["type"] == "user"
                && let Some(text) = authored_user_text(&value)
            {
                title = Some(text);
                break;
            }
        }
        let directory = directory.ok_or(Error::Unavailable)?;
        let modified = modified(&metadata);
        let updated_at = i64::try_from(modified / 1000)
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
            .and_then(|date| {
                UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
            });
        Ok(Record {
            session: NativeSession {
                id: id.to_string(),
                directory: Some(directory),
                title,
                model: None,
                created_at,
                updated_at,
            },
            cursor: SessionCursor { modified, id },
            file,
        })
    }
}

fn transcript(mut file: File, id: Uuid) -> Result<(Vec<HistoryTurn>, bool), Error> {
    let size = file.metadata().map_err(|_| Error::Unavailable)?.len();
    let offset = size.saturating_sub(HISTORY_BYTES);
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| Error::Unavailable)?;
    let mut reader = BufReader::new(file.take(HISTORY_BYTES));
    let mut line = Vec::new();
    let mut earlier = offset > 0;
    if earlier {
        reader.skip_until(b'\n').map_err(|_| Error::Unavailable)?;
    }
    let mut turns: VecDeque<HistoryTurn> = VecDeque::new();
    let mut entries = HashSet::new();
    let mut branch = TranscriptBranch::default();
    while next_record(&mut reader, &mut line)? {
        let Some(value) = serde_json::from_slice::<Value>(&line)
            .ok()
            .filter(Value::is_object)
        else {
            if let Some(turn) = turns.back_mut() {
                turn.allows_text_continuation = false;
            }
            continue;
        };
        let entry = value["uuid"].as_str().and_then(|uuid| parse_id(uuid).ok());
        let record_type = value["type"].as_str();
        let message = &value["message"];
        let allows_text_continuation = line.ends_with(b"\n")
            && !has_native_tool_record(message)
            && (!matches!(record_type, Some("user" | "assistant"))
                || (entry.is_some()
                    && message["role"].as_str() == record_type
                    && (message["content"].is_array() || message["content"].is_string())));
        if !belongs_to(&value, id) {
            if value["isSidechain"] != true
                && value["sessionId"]
                    .as_str()
                    .and_then(|session| parse_id(session).ok())
                    .is_none()
                && !allows_text_continuation
                && let Some(turn) = turns.back_mut()
            {
                turn.allows_text_continuation = false;
            }
            continue;
        }
        let parent = value["parentUuid"]
            .as_str()
            .and_then(|uuid| parse_id(uuid).ok());
        if !allows_text_continuation
            && parent.is_none_or(|parent| {
                branch.links.contains_key(&parent) || !entries.contains(&parent)
            })
            && let Some(turn) = turns.back_mut()
        {
            turn.allows_text_continuation = false;
        }
        let Some(entry) = entry else {
            continue;
        };
        if !entries.insert(entry) {
            continue;
        }
        if value["type"] == "user"
            && value["isMeta"] != true
            && let Some(text) = authored_user_text(&value)
        {
            branch.finish(turns.back_mut(), parent);
            if turns.len() == HISTORY_TURNS {
                turns.pop_front();
                earlier = true;
            }
            turns.push_back(HistoryTurn {
                id: entry,
                user: text,
                assistant: None,
                model: None,
                tools: ToolHistory::default(),
                status: TurnStatus::Unknown,
                allows_text_continuation,
            });
            branch.links.insert(
                entry,
                HistoryLink {
                    parent: None,
                    tools: Vec::new(),
                    assistant: None,
                    model: None,
                    status: None,
                },
            );
            branch.leaf = Some(entry);
            continue;
        }
        let linked = parent.is_some_and(|parent| branch.links.contains_key(&parent));
        if !linked {
            continue;
        }
        let changes = tool_changes(&value);
        let assistant = value["type"] == "assistant"
            && value["isMeta"] != true
            && !is_resume_placeholder(&value);
        if !changes.is_empty() || assistant {
            branch.leaf = Some(entry);
        }
        let (text, status) = if assistant {
            if value["isApiErrorMessage"] == true {
                (None, Some(TurnStatus::Failed))
            } else {
                (
                    public_text(&value["message"]["content"]),
                    Some(match value["message"]["stop_reason"].as_str() {
                        Some("end_turn" | "stop_sequence") => TurnStatus::Completed,
                        _ => TurnStatus::Unknown,
                    }),
                )
            }
        } else {
            (None, (!changes.is_empty()).then_some(TurnStatus::Unknown))
        };
        branch.links.insert(
            entry,
            HistoryLink {
                parent,
                tools: changes,
                assistant: text,
                model: (assistant && value["isApiErrorMessage"] != true)
                    .then(|| assistant_model(&value["message"]))
                    .flatten(),
                status,
            },
        );
    }
    branch.finish(turns.back_mut(), None);
    Ok((turns.into(), earlier))
}

impl HistoryTurn {
    fn project(self) -> NativeHistoryTurn {
        let identity = turn_identity(self.id);
        let id = identity
            .public_hint
            .as_ref()
            .expect("UUID turn has a public hint");
        let mut items = vec![user_item(id, &self.user)];
        items.extend(self.tools.items("claude-history-tool", id));
        if let Some(text) = self.assistant {
            let status = match self.status {
                TurnStatus::Completed => TextStatus::Completed,
                TurnStatus::Stopped => TextStatus::Cancelled,
                TurnStatus::Failed => TextStatus::Failed,
                _ => TextStatus::Unknown,
            };
            items.push(assistant_item(id, &text, status));
        }
        NativeHistoryTurn {
            identity,
            status: self.status,
            items,
            model: self.model,
            allows_text_continuation: self.allows_text_continuation,
        }
    }
}

fn has_native_tool_record(message: &Value) -> bool {
    message["stop_reason"] == "tool_use"
        || message["content"].as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| {
                block["type"].as_str().is_some_and(|kind| {
                    matches!(kind, "tool_use" | "tool_result")
                        || kind.ends_with("_tool_use")
                        || kind.ends_with("_tool_result")
                })
            })
        })
}

fn tool_changes(record: &Value) -> Vec<ToolChange> {
    if record["isMeta"] == true || record["isApiErrorMessage"] == true {
        return Vec::new();
    }
    let Some(content) = record["message"]["content"].as_array() else {
        return Vec::new();
    };
    content
        .iter()
        .filter_map(|block| {
            match (
                record["type"].as_str(),
                record["message"]["role"].as_str(),
                block["type"].as_str(),
            ) {
                (Some("assistant"), Some("assistant"), Some("tool_use")) => {
                    let id = bounded_tool_field(&block["id"])?;
                    let name = bounded_tool_field(&block["name"])?;
                    Some(ToolChange::Started(id.into(), name.into()))
                }
                (Some("user"), Some("user"), Some("tool_result")) => {
                    let id = bounded_tool_field(&block["tool_use_id"])?;
                    let failed = match block.get("is_error") {
                        Some(value) => value.as_bool()?,
                        None => false,
                    };
                    Some(ToolChange::Finished(id.into(), failed))
                }
                _ => None,
            }
        })
        .take(32)
        .collect()
}

fn bounded_tool_field(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|text| !text.is_empty() && text.len() <= 128)
}

pub(crate) fn user_item(id: &Id, text: &str) -> NativeItem {
    NativeItem {
        key: ItemKey {
            domain: "claude-user",
            value: id.as_str().into(),
        },
        projection: TimelineItem::User {
            item_id: id.clone(),
            turn_id: id.clone(),
            text: text[..text.floor_char_boundary(4096.min(text.len()))].into(),
            status: TextStatus::Completed,
            truncated: text.len() > 4096,
        },
    }
}

pub(crate) fn assistant_item(id: &Id, text: &str, status: TextStatus) -> NativeItem {
    NativeItem {
        key: ItemKey {
            domain: "claude-assistant",
            value: id.as_str().into(),
        },
        projection: TimelineItem::Assistant {
            item_id: id.clone(),
            turn_id: id.clone(),
            text: text[..text.floor_char_boundary(4096.min(text.len()))].into(),
            status,
            truncated: text.len() > 4096,
        },
    }
}

fn next_record(reader: &mut impl BufRead, buffer: &mut Vec<u8>) -> Result<bool, Error> {
    buffer.clear();
    reader
        .read_until(b'\n', buffer)
        .map(|bytes| bytes > 0)
        .map_err(|_| Error::Unavailable)
}

fn belongs_to(record: &Value, session: Uuid) -> bool {
    record["sessionId"]
        .as_str()
        .and_then(|id| parse_id(id).ok())
        == Some(session)
        && record["isSidechain"] != true
}

pub(crate) fn assistant_model(message: &Value) -> Option<Id> {
    if message["role"] != "assistant" {
        return None;
    }
    let name = message["model"].as_str()?;
    if name == "<synthetic>" {
        return None;
    }
    reported_model(name)
}

fn is_resume_placeholder(record: &Value) -> bool {
    let message = &record["message"];
    record["isApiErrorMessage"] == false
        && message["role"] == "assistant"
        && message["model"] == "<synthetic>"
        && message["stop_reason"] == "stop_sequence"
        && message["content"].as_array().is_some_and(|blocks| {
            matches!(blocks.as_slice(), [block]
                if block["type"] == "text" && block["text"] == "No response requested.")
        })
}

fn authored_user_text(value: &Value) -> Option<String> {
    if value["message"]["role"] != "user" || value["isVisibleInTranscriptOnly"] == true {
        return None;
    }
    let text = public_text(&value["message"]["content"])?;
    (![
        "<system-reminder>",
        "<local-command-",
        "<command-",
        "<task-notification>",
    ]
    .iter()
    .any(|prefix| text.trim_start().starts_with(prefix)))
    .then_some(text)
}

pub(crate) fn public_text(content: &Value) -> Option<String> {
    let mut text = String::new();
    if let Some(value) = content.as_str() {
        append_text(&mut text, value);
    } else if let Some(blocks) = content.as_array() {
        for block in blocks.iter().filter(|block| block["type"] == "text") {
            if let Some(value) = block["text"].as_str() {
                append_text(&mut text, value);
            }
        }
    }
    (!text.is_empty()).then_some(text)
}

fn append_text(target: &mut String, value: &str) {
    if !target.is_empty() {
        target.push_str("\n\n");
    }
    let remaining = TEXT_BYTES.saturating_sub(target.len());
    target.push_str(&value[..value.floor_char_boundary(remaining.min(value.len()))]);
    target.truncate(target.floor_char_boundary(TEXT_BYTES.min(target.len())));
}

fn timestamp(value: &str) -> Option<UtcTimestamp> {
    let date = DateTime::parse_from_rfc3339(value).ok()?.to_utc();
    UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
}

fn transcript_id(path: &Path) -> Option<Uuid> {
    (path.extension()?.to_str()? == "jsonl")
        .then(|| parse_id(path.file_stem()?.to_str()?).ok())
        .flatten()
}

fn modified(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

pub(crate) fn project_key(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() {
                letter
            } else {
                '-'
            }
        })
        .collect()
}
