use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use chrono::{DateTime, SecondsFormat};
use omuvo_agent_core::{ItemKey, NativeHistoryTurn, NativeItem, ToolHistory, reported_model};
use omuvo_protocol::{TextStatus, TimelineItem, TurnStatus, UtcTimestamp};
use serde_json::Value;

use super::{
    Earlier, Error, Id, NativeHistory, NativeSession, NativeSessionPage, SessionCursor,
    TurnIdentity, Uuid, parse_id,
};

const MAX_SCAN: usize = 24_000;
const HISTORY_BYTES: u64 = 8 * 1024 * 1024;
const HISTORY_TURNS: usize = 64;
pub(crate) const TEXT_BYTES: usize = 4096;

#[derive(Clone)]
pub(crate) struct Directory {
    pub config: PathBuf,
    pub sessions: Option<PathBuf>,
    pub workspace: PathBuf,
}

pub(crate) struct Record {
    pub session: NativeSession,
    pub path: PathBuf,
    file: File,
}

const TAIL_CHUNK_BYTES: usize = 8 * 1024;

impl Record {
    pub fn last_entry(&mut self) -> Result<Option<Id>, Error> {
        let size = self.file.metadata().map_err(|_| Error::Unavailable)?.len();
        if size == 0 {
            return Err(Error::Unavailable);
        }
        let floor = size.saturating_sub(HISTORY_BYTES);
        let mut cursor = size;
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let mut stripped_trailing_newline = false;
        let mut found_boundary = false;

        while cursor > floor {
            let start = cursor.saturating_sub(TAIL_CHUNK_BYTES as u64).max(floor);
            let len = (cursor - start) as usize;
            self.file
                .seek(SeekFrom::Start(start))
                .map_err(|_| Error::Unavailable)?;
            let mut buffer = vec![0u8; len];
            self.file
                .read_exact(&mut buffer)
                .map_err(|_| Error::Unavailable)?;
            let slice = if !stripped_trailing_newline {
                if buffer.last() != Some(&b'\n') {
                    return Err(Error::Unavailable);
                }
                stripped_trailing_newline = true;
                &buffer[..buffer.len() - 1]
            } else {
                &buffer[..]
            };
            if let Some(index) = slice.iter().rposition(|byte| *byte == b'\n') {
                chunks.push(slice[index + 1..].to_vec());
                found_boundary = true;
                cursor = start + index as u64 + 1;
                break;
            }
            chunks.push(slice.to_vec());
            cursor = start;
        }
        if self.file.metadata().map_err(|_| Error::Unavailable)?.len() != size {
            return Err(Error::Unavailable);
        }
        if !found_boundary && floor > 0 {
            return Err(Error::Capacity);
        }
        let total: usize = chunks.iter().map(Vec::len).sum();
        let mut last_line = Vec::with_capacity(total);
        for chunk in chunks.into_iter().rev() {
            last_line.extend_from_slice(&chunk);
        }
        let entry: Value = serde_json::from_slice(&last_line).map_err(|_| Error::Unavailable)?;
        if entry["type"] == "session" {
            return if !found_boundary && cursor == 0 {
                Ok(None)
            } else {
                Err(Error::Unavailable)
            };
        }
        entry_id(&entry).map(Some).ok_or(Error::Unavailable)
    }
}

impl Directory {
    pub fn new(config: &Path, sessions: Option<PathBuf>, workspace: &Path) -> Result<Self, Error> {
        let workspace = workspace
            .canonicalize()
            .ok()
            .filter(|path| path.is_dir())
            .ok_or(Error::InvalidRequest)?;
        if sessions.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err(Error::InvalidRequest);
        }
        Ok(Self {
            config: config.to_path_buf(),
            sessions,
            workspace,
        })
    }

    pub fn workspace_path(&self, path: &Path) -> Result<PathBuf, Error> {
        path.canonicalize()
            .ok()
            .filter(|canonical| canonical.starts_with(&self.workspace) && canonical.is_dir())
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
        let mut sessions = Vec::new();
        let mut next_cursor = None;
        if !archived {
            let mut candidates = self.candidates(None)?;
            candidates.sort_unstable_by(|left, right| right.0.cmp(&left.0));
            let mut seen = HashSet::new();
            let mut previous = None;
            for (key, path) in candidates {
                if cursor.is_some_and(|cursor| key >= cursor) || seen.contains(&key.id) {
                    continue;
                }
                let Ok(record) = self.record(path, key) else {
                    continue;
                };
                if sessions.len() == limit as usize {
                    next_cursor = previous.map(SessionCursor::encode);
                    break;
                }
                seen.insert(key.id);
                sessions.push(record.session);
                previous = Some(key);
            }
        }
        Ok(NativeSessionPage {
            sessions,
            next_cursor,
        })
    }

    pub fn locate(&self, id: Uuid) -> Result<Record, Error> {
        let mut matching = None;
        for (key, path) in self.candidates(Some(id))? {
            match self.record(path, key) {
                Ok(_) if matching.is_some() => return Err(Error::Unavailable),
                Ok(record) => matching = Some(record),
                Err(Error::Missing) => {}
                Err(error) => return Err(error),
            }
        }
        matching.ok_or(Error::Missing)
    }

    pub fn read(&self, id: Uuid) -> Result<NativeHistory, Error> {
        let Record { session, file, .. } = self.locate(id)?;
        let (turns, earlier) = transcript(file)?;
        Ok(NativeHistory {
            session,
            turns,
            earlier,
        })
    }

    fn candidates(&self, session: Option<Uuid>) -> Result<Vec<(SessionCursor, PathBuf)>, Error> {
        let root = self
            .sessions
            .clone()
            .unwrap_or_else(|| self.config.join("sessions"));
        match fs::symlink_metadata(&root) {
            Ok(metadata) if metadata.is_dir() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            _ => return Err(Error::Unavailable),
        }
        let mut entries_seen = 0;
        let mut candidates = Vec::new();
        if self.sessions.is_some() {
            scan_project(&root, session, &mut entries_seen, &mut candidates)?;
            return Ok(candidates);
        }
        let prefix = project_key(&self.workspace);
        let projects = fs::read_dir(&root).map_err(|_| Error::Unavailable)?;
        for project in projects {
            entries_seen += 1;
            if entries_seen > MAX_SCAN {
                return Err(Error::Capacity);
            }
            let project = project.map_err(|_| Error::Unavailable)?;
            let name = project.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(tail) = name.strip_prefix(&prefix) else {
                continue;
            };
            if !tail.starts_with('-') || !project.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            scan_project(&project.path(), session, &mut entries_seen, &mut candidates)?;
        }
        Ok(candidates)
    }

    fn record(&self, path: PathBuf, key: SessionCursor) -> Result<Record, Error> {
        if !path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file())
        {
            return Err(Error::Unavailable);
        }
        let mut file = File::open(&path).map_err(|_| Error::Unavailable)?;
        let mut reader = BufReader::new((&mut file).take(64 * 1024));
        let mut line = Vec::new();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|_| Error::Unavailable)?
            == 0
        {
            return Err(Error::Unavailable);
        }
        let header: Value = serde_json::from_slice(&line).map_err(|_| Error::Unavailable)?;
        if header["type"] != "session"
            || header["version"] != 3
            || header["id"].as_str().and_then(|id| parse_id(id).ok()) != Some(key.id)
        {
            return Err(Error::Unavailable);
        }
        let cwd = header["cwd"]
            .as_str()
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .ok_or(Error::Unavailable)?;
        let directory = self.workspace_path(cwd).map_err(|_| Error::Missing)?;
        if self.sessions.is_none()
            && path
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                != Some(format!("{}--", project_key(&directory)).as_str())
        {
            return Err(Error::Unavailable);
        }
        let updated_at = i64::try_from(key.modified)
            .ok()
            .and_then(DateTime::from_timestamp_millis)
            .and_then(|date| {
                UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
            });
        Ok(Record {
            session: NativeSession {
                id: key.id.to_string(),
                directory: Some(directory),
                title: title(&mut reader)?,
                model: None,
                created_at: header["timestamp"].as_str().and_then(timestamp),
                updated_at,
            },
            path,
            file,
        })
    }
}

fn scan_project(
    directory: &Path,
    session: Option<Uuid>,
    entries_seen: &mut usize,
    candidates: &mut Vec<(SessionCursor, PathBuf)>,
) -> Result<(), Error> {
    for entry in fs::read_dir(directory).map_err(|_| Error::Unavailable)? {
        *entries_seen += 1;
        if *entries_seen > MAX_SCAN {
            return Err(Error::Capacity);
        }
        let entry = entry.map_err(|_| Error::Unavailable)?;
        let path = entry.path();
        let Some(id) = transcript_id(&path) else {
            continue;
        };
        if session.is_some_and(|session| id != session) {
            continue;
        }
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            if session.is_some() {
                return Err(Error::Unavailable);
            }
            continue;
        }
        let metadata = entry.metadata().map_err(|_| Error::Unavailable)?;
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|time| u64::try_from(time.as_millis()).ok())
            .unwrap_or_default();
        candidates.push((SessionCursor { modified, id }, path));
    }
    Ok(())
}

fn title(reader: &mut impl BufRead) -> Result<Option<String>, Error> {
    let mut line = Vec::new();
    while reader
        .read_until(b'\n', &mut line)
        .map_err(|_| Error::Unavailable)?
        > 0
    {
        let entry = serde_json::from_slice::<Value>(&line);
        line.clear();
        if let Ok(entry) = entry
            && entry["type"] == "message"
            && entry["message"]["role"] == "user"
            && let Some(text) = public_text(&entry["message"]["content"])
        {
            return Ok(Some(
                text[..text.floor_char_boundary(256.min(text.len()))].to_owned(),
            ));
        }
    }
    Ok(None)
}

fn transcript(mut file: File) -> Result<(Vec<NativeHistoryTurn>, Earlier), Error> {
    let size = file.metadata().map_err(|_| Error::Unavailable)?.len();
    let offset = size.saturating_sub(HISTORY_BYTES);
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| Error::Unavailable)?;
    let mut reader = BufReader::new(file.take(HISTORY_BYTES));
    if offset > 0 {
        reader.skip_until(b'\n').map_err(|_| Error::Unavailable)?;
    }
    let mut entries = HashMap::new();
    let mut leaf = None;
    let mut line = Vec::new();
    while reader
        .read_until(b'\n', &mut line)
        .map_err(|_| Error::Unavailable)?
        > 0
    {
        if line.last() != Some(&b'\n') {
            break;
        }
        let entry: Value = serde_json::from_slice(&line).map_err(|_| Error::Unavailable)?;
        line.clear();
        if entry["type"] == "session" {
            continue;
        }
        let id = entry_id(&entry).ok_or(Error::Unavailable)?;
        if entries.insert(id.clone(), entry).is_some() {
            return Err(Error::Unavailable);
        }
        leaf = Some(id);
    }
    let mut branch = Vec::new();
    let mut earlier = offset > 0;
    while let Some(id) = leaf {
        let Some(entry) = entries.remove(&id) else {
            if offset == 0 {
                return Err(Error::Unavailable);
            }
            earlier = true;
            break;
        };
        leaf = entry["parentId"].as_str().and_then(|id| Id::new(id).ok());
        branch.push((id, entry));
    }
    let mut turns: VecDeque<NativeHistoryTurn> = VecDeque::new();
    let mut tools = ToolHistory::default();
    for (id, entry) in branch.into_iter().rev() {
        if entry["type"] != "message" {
            continue;
        }
        let message = &entry["message"];
        match message["role"].as_str() {
            Some("user") => {
                let Some(text) = public_text(&message["content"]) else {
                    continue;
                };
                append_tools(turns.back_mut(), std::mem::take(&mut tools))?;
                if turns.len() == HISTORY_TURNS {
                    earlier = true;
                    turns.pop_front();
                }
                turns.push_back(NativeHistoryTurn {
                    identity: TurnIdentity {
                        native_id: id.as_str().to_owned(),
                        public_hint: None,
                    },
                    status: TurnStatus::Unknown,
                    items: vec![item(&id, &id, &text, None)],
                    model: None,
                    allows_text_continuation: false,
                });
            }
            Some("assistant") => {
                let Some(turn) = turns.back_mut() else {
                    continue;
                };
                if let Some(model) = message["model"].as_str().and_then(reported_model) {
                    turn.model = Some(model);
                }
                let user = Id::new(&turn.identity.native_id).map_err(|_| Error::Unavailable)?;
                if let Some(content) = message["content"].as_array() {
                    for block in content {
                        if block["type"] == "toolCall"
                            && let (Some(id), Some(name)) =
                                (block["id"].as_str(), block["name"].as_str())
                        {
                            tools.started(id, name);
                        }
                    }
                }
                turn.status = assistant_outcome(message);
                let status = match turn.status {
                    TurnStatus::Completed => TextStatus::Completed,
                    TurnStatus::Stopped => TextStatus::Cancelled,
                    TurnStatus::Failed => TextStatus::Failed,
                    _ => TextStatus::Unknown,
                };
                turn.items.retain(|old| old.key.domain != "pi-assistant");
                if let Some(text) = public_text(&message["content"]) {
                    turn.items.push(item(&user, &user, &text, Some(status)));
                }
            }
            Some("toolResult") => {
                if let (Some(id), Some(failed)) =
                    (message["toolCallId"].as_str(), message["isError"].as_bool())
                {
                    tools.finished(id, failed);
                }
            }
            _ => {}
        }
    }
    append_tools(turns.back_mut(), tools)?;
    Ok((
        turns.into(),
        if earlier {
            Earlier::Omitted
        } else {
            Earlier::None
        },
    ))
}

fn append_tools(turn: Option<&mut NativeHistoryTurn>, tools: ToolHistory) -> Result<(), Error> {
    if let Some(turn) = turn {
        let id = Id::new(&turn.identity.native_id).map_err(|_| Error::Unavailable)?;
        let before_reply = turn
            .items
            .partition_point(|item| item.key.domain != "pi-assistant");
        turn.items.splice(
            before_reply..before_reply,
            tools.items("pi-history-tool", &id),
        );
    }
    Ok(())
}

pub(crate) fn item(
    native_id: &Id,
    public_id: &Id,
    text: &str,
    assistant: Option<TextStatus>,
) -> NativeItem {
    let truncated = text.len() > TEXT_BYTES;
    let text = text[..text.floor_char_boundary(TEXT_BYTES.min(text.len()))].into();
    let (domain, projection) = match assistant {
        Some(status) => (
            "pi-assistant",
            TimelineItem::Assistant {
                item_id: public_id.clone(),
                turn_id: public_id.clone(),
                text,
                status,
                truncated,
            },
        ),
        None => (
            "pi-user",
            TimelineItem::User {
                item_id: public_id.clone(),
                turn_id: public_id.clone(),
                text,
                status: TextStatus::Completed,
                truncated,
            },
        ),
    };
    NativeItem {
        key: ItemKey {
            domain,
            value: native_id.as_str().to_owned(),
        },
        projection,
    }
}

pub(crate) fn assistant_outcome(message: &Value) -> TurnStatus {
    match message["stopReason"].as_str() {
        Some("stop" | "length") => TurnStatus::Completed,
        Some("aborted") => TurnStatus::Stopped,
        Some("error") => TurnStatus::Failed,
        _ => TurnStatus::Unknown,
    }
}

pub(crate) fn entry_id(value: &Value) -> Option<Id> {
    let id = value["id"].as_str()?;
    if (id.len() == 8 && id.bytes().all(|byte| byte.is_ascii_hexdigit())) || parse_id(id).is_ok() {
        Id::new(id).ok()
    } else {
        None
    }
}

pub(crate) fn public_text(content: &Value) -> Option<String> {
    if let Some(text) = content.as_str() {
        return (!text.is_empty()).then(|| text.to_owned());
    }
    let mut text = String::new();
    for block in content.as_array()? {
        if block["type"] == "text"
            && let Some(value) = block["text"].as_str()
        {
            text.push_str(value);
        }
    }
    (!text.is_empty()).then_some(text)
}

fn transcript_id(path: &Path) -> Option<Uuid> {
    if path.extension()?.to_str()? != "jsonl" {
        return None;
    }
    parse_id(path.file_stem()?.to_str()?.rsplit_once('_')?.1).ok()
}

fn timestamp(value: &str) -> Option<UtcTimestamp> {
    let date = DateTime::parse_from_rfc3339(value).ok()?.to_utc();
    UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
}

pub(crate) fn project_key(path: &Path) -> String {
    format!(
        "--{}",
        path.to_string_lossy()
            .trim_start_matches(['/', '\\'])
            .replace(['/', '\\', ':'], "-")
    )
}

#[cfg(test)]
mod tail_tests {
    use super::*;
    use std::io::Write;

    fn make_record(contents: &[u8]) -> (PathBuf, Record) {
        let dir = std::env::temp_dir().join(format!("omuvo-pi-tail-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");
        fs::write(&path, contents).unwrap();
        let file = File::open(&path).unwrap();
        let record = Record {
            session: NativeSession {
                id: Uuid::new_v4().to_string(),
                directory: None,
                title: None,
                model: None,
                created_at: None,
                updated_at: None,
            },
            path: path.clone(),
            file,
        };
        (dir, record)
    }

    #[test]
    fn last_entry_scans_backward_across_chunks_and_enforces_invariants() {
        let header = "{\"type\":\"session\",\"version\":3}\n";
        let (dir, mut record) = make_record(header.as_bytes());
        assert_eq!(record.last_entry().unwrap(), None);
        let _ = fs::remove_dir_all(dir);

        let (dir, mut record) = make_record(b"");
        assert!(matches!(record.last_entry(), Err(Error::Unavailable)));
        let _ = fs::remove_dir_all(dir);

        let (dir, mut record) = make_record(b"{\"id\":\"a1b2c3d4\",\"type\":\"message\"}");
        assert!(matches!(record.last_entry(), Err(Error::Unavailable)));
        let _ = fs::remove_dir_all(dir);

        // Multi-chunk file (>32 KiB) with short final line
        let mut buf = Vec::from(header.as_bytes());
        let padding = "x".repeat(4096);
        for i in 0..9 {
            writeln!(
                buf,
                "{{\"id\":\"{:08x}\",\"type\":\"message\",\"pad\":\"{padding}\"}}",
                i + 1
            )
            .unwrap();
        }
        buf.extend_from_slice(b"{\"id\":\"deadbeef\",\"type\":\"message\"}\n");
        let (dir, mut record) = make_record(&buf);
        assert_eq!(record.last_entry().unwrap().unwrap().as_str(), "deadbeef");
        let _ = fs::remove_dir_all(dir);

        // Single final line spanning multiple 8 KiB chunks (>20 KiB)
        let mut buf = Vec::from(header.as_bytes());
        let long_text = "y".repeat(20_000);
        writeln!(
            buf,
            "{{\"id\":\"cafebabe\",\"type\":\"message\",\"text\":\"{long_text}\"}}"
        )
        .unwrap();
        let (dir, mut record) = make_record(&buf);
        assert_eq!(record.last_entry().unwrap().unwrap().as_str(), "cafebabe");
        let _ = fs::remove_dir_all(dir);
    }
}
