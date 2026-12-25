use std::{
    cell::Cell,
    collections::HashSet,
    fs::{self, File, OpenOptions},
    path::Path,
};

use chrono::{SecondsFormat, Utc};
use omuvo_protocol::{
    Id, MAX_WORKBENCH_STATE_BYTES, OperationDetails, OperationReceipt, OperationStatus, TurnStatus,
    UtcTimestamp, WorkbenchResult, WorkbenchState,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{StartupError, new_id};

const QUERY_SECONDS: i64 = 24 * 60 * 60;
const MAX_OPERATION_IDS: u32 = 65_536;
const INITIAL_WORKBENCH_REVISION: &str = "0";

pub(crate) struct Store {
    db: Connection,
    operation_count: Cell<u32>,
    _lock: File,
}

pub(crate) struct Record {
    pub intent: Vec<u8>,
    pub deadline: i64,
    pub receipt: OperationReceipt,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StartupError> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path).map_err(|_| StartupError::State)?;
        secure_directory(path)?;

        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options
            .open(path.join("runtime.lock"))
            .map_err(|_| StartupError::State)?;
        lock.try_lock().map_err(|_| StartupError::StateInUse)?;

        let db_path = path.join("runtime.sqlite3");
        secure_database_file(&db_path)?;
        secure_optional_sidecar(&path.join("runtime.sqlite3-wal"))?;
        secure_optional_sidecar(&path.join("runtime.sqlite3-shm"))?;
        let db = Connection::open(&db_path).map_err(|_| StartupError::State)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS metadata (name TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, native TEXT NOT NULL UNIQUE);
             CREATE TABLE IF NOT EXISTS active_turns (session TEXT PRIMARY KEY, turn TEXT NOT NULL, native TEXT);
             CREATE TABLE IF NOT EXISTS turns (session TEXT NOT NULL, native TEXT NOT NULL, public TEXT NOT NULL,
                PRIMARY KEY (session, native));
             CREATE TABLE IF NOT EXISTS workspaces (session TEXT PRIMARY KEY, identity TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS workbench_states (
                principal TEXT NOT NULL, workspace TEXT NOT NULL, revision TEXT NOT NULL,
                state TEXT, PRIMARY KEY (principal, workspace)
             );
             CREATE TABLE IF NOT EXISTS workbench_withdrawn_sessions (
                workspace TEXT NOT NULL, session TEXT NOT NULL, PRIMARY KEY (workspace, session)
             );
             CREATE TABLE IF NOT EXISTS operations (
                principal TEXT NOT NULL, id TEXT NOT NULL, intent BLOB NOT NULL,
                deadline INTEGER NOT NULL, receipt TEXT, PRIMARY KEY (principal, id)
             );
             CREATE INDEX IF NOT EXISTS operations_live_deadline ON operations (deadline)
                WHERE receipt IS NOT NULL;",
        ).map_err(|_| StartupError::State)?;
        migrate_sessions(&db).map_err(|_| StartupError::State)?;
        migrate_turn_outcomes(&db).map_err(|_| StartupError::State)?;

        let operation_count = db
            .query_row(
                "SELECT COUNT(*) FROM (SELECT 1 FROM operations LIMIT ?1)",
                [MAX_OPERATION_IDS + 1],
                |row| row.get::<_, u32>(0),
            )
            .map_err(|_| StartupError::State)?;
        if operation_count > MAX_OPERATION_IDS {
            return Err(StartupError::State);
        }
        let mut store = Self {
            db,
            operation_count: Cell::new(operation_count),
            _lock: lock,
        };
        store.recover().map_err(|_| StartupError::State)?;
        Ok(store)
    }

    pub fn cursor_key(&self) -> rusqlite::Result<String> {
        let generated = format!("{}{}", Uuid::new_v4(), Uuid::new_v4());
        self.db.execute(
            "INSERT OR IGNORE INTO metadata VALUES ('cursor-key', ?1)",
            [&generated],
        )?;
        self.db.query_row(
            "SELECT value FROM metadata WHERE name='cursor-key'",
            [],
            |row| row.get(0),
        )
    }

    pub fn session(
        &self,
        profile: &Id,
        native: &str,
        assigned: Option<&Id>,
    ) -> rusqlite::Result<Id> {
        if assigned.is_none()
            && let Some(existing) = self.known_session(profile, native)?
        {
            return Ok(existing);
        }
        let id = assigned.cloned().unwrap_or_else(new_id);
        self.db.execute(
            "INSERT OR IGNORE INTO sessions (id, profile, native) VALUES (?1, ?2, ?3)",
            params![id.as_str(), profile.as_str(), native],
        )?;
        self.known_session(profile, native)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)
    }

    pub fn ensure_sessions(&self, entries: &[(&Id, &str)]) -> rusqlite::Result<Vec<Id>> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let mut resolved: Vec<Option<Id>> = Vec::with_capacity(entries.len());
        let mut missing = Vec::new();
        {
            let mut query = self
                .db
                .prepare("SELECT id FROM sessions WHERE profile=?1 AND native=?2")?;
            for (index, (profile, native)) in entries.iter().enumerate() {
                let existing = query
                    .query_row(params![profile.as_str(), native], |row| {
                        row.get::<_, String>(0)
                    })
                    .optional()?
                    .map(|value| Id::new(value).map_err(|_| rusqlite::Error::InvalidQuery))
                    .transpose()?;
                if existing.is_none() {
                    missing.push(index);
                }
                resolved.push(existing);
            }
        }
        if !missing.is_empty() {
            let transaction = self.db.unchecked_transaction()?;
            {
                let mut insert = transaction.prepare(
                    "INSERT OR IGNORE INTO sessions (id, profile, native) VALUES (?1, ?2, ?3)",
                )?;
                let mut lookup = transaction
                    .prepare("SELECT id FROM sessions WHERE profile=?1 AND native=?2")?;
                for index in missing {
                    let (profile, native) = entries[index];
                    let id = new_id();
                    insert.execute(params![id.as_str(), profile.as_str(), native])?;
                    let value: String =
                        lookup.query_row(params![profile.as_str(), native], |row| row.get(0))?;
                    resolved[index] =
                        Some(Id::new(value).map_err(|_| rusqlite::Error::InvalidQuery)?);
                }
            }
            transaction.commit()?;
        }
        resolved
            .into_iter()
            .map(|id| id.ok_or(rusqlite::Error::QueryReturnedNoRows))
            .collect()
    }

    pub fn known_session(&self, profile: &Id, native: &str) -> rusqlite::Result<Option<Id>> {
        self.db
            .query_row(
                "SELECT id FROM sessions WHERE profile=?1 AND native=?2",
                params![profile.as_str(), native],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|value| Id::new(value).map_err(|_| rusqlite::Error::InvalidQuery))
            .transpose()
    }

    pub fn native(&self, session: &Id) -> rusqlite::Result<Option<(Id, String)>> {
        self.db
            .query_row(
                "SELECT profile, native FROM sessions WHERE id=?1",
                [session.as_str()],
                |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
            )
            .optional()
            .and_then(|row| {
                row.map(|(profile, native)| {
                    Id::new(profile)
                        .map(|profile| (profile, native))
                        .map_err(|_| rusqlite::Error::InvalidQuery)
                })
                .transpose()
            })
    }

    pub fn reserve_turn(&self, session: &Id, turn: &Id) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO active_turns VALUES (?1, ?2, NULL)",
            params![session.as_str(), turn.as_str()],
        )?;
        Ok(())
    }

    pub fn dispatch_recovery(
        &self,
        session: &Id,
        previous: &Id,
        turn: &Id,
        principal: &str,
        receipt: &OperationReceipt,
    ) -> rusqlite::Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        let updated = transaction.execute(
            "UPDATE active_turns SET turn=?3, native=NULL WHERE session=?1 AND turn=?2",
            params![session.as_str(), previous.as_str(), turn.as_str()],
        )?;
        if updated != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        self.update(principal, receipt)?;
        transaction.commit()
    }

    pub fn bind_turn(&self, session: &Id, turn: &Id, native: &str) -> rusqlite::Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO turns VALUES (?1, ?2, ?3)",
            params![session.as_str(), native, turn.as_str()],
        )?;
        let bound = transaction.execute(
            "UPDATE active_turns SET native=?2 WHERE session=?1 AND turn=?3 AND native IS NULL",
            params![session.as_str(), native, turn.as_str()],
        )?;
        if bound != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        transaction.commit()
    }

    pub fn turn_id(&self, session: &Id, native: &str) -> rusqlite::Result<Option<Id>> {
        self.db
            .query_row(
                "SELECT public FROM turns WHERE session=?1 AND native=?2",
                params![session.as_str(), native],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|value| Id::new(value).map_err(|_| rusqlite::Error::InvalidQuery))
            .transpose()
    }

    pub fn bind_workspace(&self, session: &Id, identity: &str) -> rusqlite::Result<bool> {
        self.db.execute(
            "INSERT OR IGNORE INTO workspaces VALUES (?1, ?2)",
            params![session.as_str(), identity],
        )?;
        let bound = self.db.query_row(
            "SELECT identity FROM workspaces WHERE session=?1",
            [session.as_str()],
            |row| row.get::<_, String>(0),
        )?;
        Ok(bound == identity)
    }

    pub fn read_workbench(
        &self,
        principal: &str,
        workspace: &str,
    ) -> rusqlite::Result<WorkbenchResult> {
        let current = self
            .db
            .query_row(
                "SELECT revision, state FROM workbench_states WHERE principal=?1 AND workspace=?2",
                params![principal, workspace],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((revision, payload)) = current else {
            return Ok(WorkbenchResult {
                revision: Id::new(INITIAL_WORKBENCH_REVISION).expect("static revision ID"),
                state: None,
            });
        };
        let revision = Id::new(revision).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let state = payload.as_deref().map(decode_workbench_state).transpose()?;
        Ok(WorkbenchResult { revision, state })
    }

    pub fn withdraw_workbench_session(
        &self,
        workspace: &str,
        session: &Id,
    ) -> rusqlite::Result<bool> {
        let transaction = self.db.unchecked_transaction()?;
        let candidate =
            serde_json::to_string(session).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut query = transaction.prepare(
            "SELECT principal, state FROM workbench_states
             WHERE workspace=?1 AND instr(state, ?2)>0",
        )?;
        let rows = query.query_map(params![workspace, candidate], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut changed = Vec::new();
        for row in rows {
            let (principal, payload) = row?;
            let mut state = decode_workbench_state(&payload)?;
            if remove_session_references(&mut state, session) {
                let payload =
                    serde_json::to_string(&state).map_err(|_| rusqlite::Error::InvalidQuery)?;
                changed.push((principal, payload));
            }
        }
        drop(query);
        let pruned = !changed.is_empty();
        if pruned {
            transaction.execute(
                "INSERT INTO workbench_withdrawn_sessions VALUES (?1, ?2)",
                params![workspace, session.as_str()],
            )?;
        }
        for (principal, payload) in changed {
            transaction.execute(
                "UPDATE workbench_states SET revision=?1, state=?2 WHERE principal=?3 AND workspace=?4",
                params![new_id().as_str(), payload, principal, workspace],
            )?;
        }
        transaction.commit()?;
        Ok(pruned)
    }

    pub fn restore_workbench_session(&self, workspace: &str, session: &Id) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM workbench_withdrawn_sessions WHERE workspace=?1 AND session=?2",
            params![workspace, session.as_str()],
        )?;
        Ok(())
    }

    pub fn workbench_withdrawn_sessions(&self, workspace: &str) -> rusqlite::Result<HashSet<Id>> {
        let mut query = self
            .db
            .prepare("SELECT session FROM workbench_withdrawn_sessions WHERE workspace=?1")?;
        query
            .query_map([workspace], |row| row.get::<_, String>(0))?
            .map(|session| Id::new(session?).map_err(|_| rusqlite::Error::InvalidQuery))
            .collect()
    }

    pub fn save_workbench(
        &self,
        principal: &str,
        workspace: &str,
        expected: &Id,
        state: Option<WorkbenchState>,
    ) -> rusqlite::Result<Option<WorkbenchResult>> {
        let payload = state
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let revision = new_id();
        let updated = self.db.execute(
            "INSERT INTO workbench_states (principal, workspace, revision, state)
             SELECT ?1, ?2, ?3, ?4
             WHERE ?5=?6 OR EXISTS (
                SELECT 1 FROM workbench_states WHERE principal=?1 AND workspace=?2 AND revision=?5
             )
             ON CONFLICT (principal, workspace) DO UPDATE
             SET revision=excluded.revision, state=excluded.state WHERE revision=?5",
            params![
                principal,
                workspace,
                revision.as_str(),
                payload,
                expected.as_str(),
                INITIAL_WORKBENCH_REVISION
            ],
        )?;
        Ok((updated == 1).then_some(WorkbenchResult { revision, state }))
    }

    pub fn release_turn(&self, session: &Id) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM active_turns WHERE session=?1",
            [session.as_str()],
        )?;
        Ok(())
    }

    pub fn finalize_observed_turn(
        &self,
        session: &Id,
        turn: &Id,
        native: &str,
        status: TurnStatus,
    ) -> rusqlite::Result<()> {
        let status = serde_json::to_string(&status).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let transaction = self.db.unchecked_transaction()?;
        let finalized = transaction.execute(
            "DELETE FROM active_turns WHERE session=?1 AND turn=?2 AND native=?3",
            params![session.as_str(), turn.as_str(), native],
        )?;
        if finalized != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        transaction.execute(
            "INSERT INTO turn_outcomes VALUES (?1, ?2, ?3)",
            params![session.as_str(), native, status],
        )?;
        transaction.commit()
    }

    pub fn observed_turn_status(
        &self,
        session: &Id,
        native: &str,
    ) -> rusqlite::Result<Option<TurnStatus>> {
        self.db
            .query_row(
                "SELECT status FROM turn_outcomes WHERE session=?1 AND native=?2",
                params![session.as_str(), native],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|value| serde_json::from_str(&value).map_err(|_| rusqlite::Error::InvalidQuery))
            .transpose()
    }

    pub fn active_turn(&self, session: &Id) -> rusqlite::Result<Option<(String, Option<String>)>> {
        self.db
            .query_row(
                "SELECT turn, native FROM active_turns WHERE session=?1",
                [session.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
    }

    pub fn get(&self, principal: &str, operation: &Id) -> rusqlite::Result<Option<Record>> {
        let row = self
            .db
            .query_row(
                "SELECT intent, deadline, receipt FROM operations WHERE principal=?1 AND id=?2",
                params![principal, operation.as_str()],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(intent, deadline, body)| {
            if deadline <= Utc::now().timestamp() || body.is_none() {
                if body.is_some() {
                    self.db.execute(
                        "UPDATE operations SET intent=X'', deadline=0, receipt=NULL
                         WHERE principal=?1 AND id=?2",
                        params![principal, operation.as_str()],
                    )?;
                }
                return Ok(Record {
                    intent: Vec::new(),
                    deadline: 0,
                    receipt: OperationReceipt {
                        operation_id: operation.clone(),
                        status: OperationStatus::OutcomeUnknown,
                        query_until: query_until(0)?,
                        details: None,
                        error: None,
                    },
                });
            }
            let body = body.ok_or(rusqlite::Error::InvalidQuery)?;
            let receipt = serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(Record {
                intent,
                deadline,
                receipt,
            })
        })
        .transpose()
    }

    pub fn accept(
        &self,
        principal: &str,
        operation: Id,
        intent: &[u8],
        details: OperationDetails,
    ) -> rusqlite::Result<OperationReceipt> {
        let now = Utc::now().timestamp();
        compact_expired(&self.db, now)?;
        let count = self.operation_count.get();
        if count >= MAX_OPERATION_IDS {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
                None,
            ));
        }
        let deadline = now + QUERY_SECONDS;
        let receipt = OperationReceipt {
            operation_id: operation,
            status: OperationStatus::Accepted,
            query_until: query_until(deadline)?,
            details: Some(details),
            error: None,
        };
        self.db.execute(
            "INSERT INTO operations VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                principal,
                receipt.operation_id.as_str(),
                intent,
                deadline,
                encode_receipt(&receipt)?
            ],
        )?;
        self.operation_count.set(count + 1);
        Ok(receipt)
    }

    pub fn update(&self, principal: &str, receipt: &OperationReceipt) -> rusqlite::Result<()> {
        if self.db.execute(
            "UPDATE operations SET receipt=?1 WHERE principal=?2 AND id=?3 AND receipt IS NOT NULL",
            params![
                encode_receipt(receipt)?,
                principal,
                receipt.operation_id.as_str()
            ],
        )? != 1
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(())
    }

    fn recover(&mut self) -> rusqlite::Result<()> {
        let transaction = self.db.transaction()?;
        compact_expired(&transaction, Utc::now().timestamp())?;
        {
            let mut statement = transaction
                .prepare("SELECT principal, receipt FROM operations WHERE receipt IS NOT NULL")?;
            let records = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for record in records {
                let (principal, body) = record?;
                let mut receipt: OperationReceipt =
                    serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?;
                if matches!(
                    receipt.status,
                    OperationStatus::Accepted | OperationStatus::InProgress
                ) {
                    receipt.status = OperationStatus::OutcomeUnknown;
                    transaction.execute(
                        "UPDATE operations SET receipt=?1 WHERE principal=?2 AND id=?3",
                        params![
                            encode_receipt(&receipt)?,
                            principal,
                            receipt.operation_id.as_str()
                        ],
                    )?;
                }
            }
        }
        transaction.commit()
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

fn decode_workbench_state(payload: &str) -> rusqlite::Result<WorkbenchState> {
    if payload.len() > MAX_WORKBENCH_STATE_BYTES {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let state: WorkbenchState =
        serde_json::from_str(payload).map_err(|_| rusqlite::Error::InvalidQuery)?;
    state
        .valid_shape()
        .then_some(state)
        .ok_or(rusqlite::Error::InvalidQuery)
}

fn remove_session_references(state: &mut WorkbenchState, session: &Id) -> bool {
    let mut removed = false;
    state.assignments.retain(|entry| {
        removed |= entry.session_id == *session;
        entry.session_id != *session
    });
    state.positions.retain(|entry| {
        removed |= entry.session_id == *session;
        entry.session_id != *session
    });
    if state.last_session_id.as_ref() == Some(session) {
        state.last_session_id = None;
        removed = true;
    }
    if let Some(drafts) = &mut state.drafts {
        drafts.retain(|entry| {
            removed |= entry.session_id == *session;
            entry.session_id != *session
        });
    }
    removed
}

fn migrate_sessions(db: &Connection) -> rusqlite::Result<()> {
    let transaction = db.unchecked_transaction()?;
    let schema: Option<String> = transaction
        .query_row(
            "SELECT value FROM metadata WHERE name='agent-profile'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match schema.as_deref() {
        Some("profile-scoped-v1") => return Ok(()),
        None | Some(r#"["codex","codex"]"#) => {}
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    transaction.execute_batch(
        "ALTER TABLE sessions RENAME TO legacy_sessions;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, profile TEXT NOT NULL, native TEXT NOT NULL,
             UNIQUE (profile, native));
         INSERT INTO sessions (id, profile, native)
             SELECT id, 'codex', native FROM legacy_sessions;
         DROP TABLE legacy_sessions;
         INSERT OR REPLACE INTO metadata VALUES ('agent-profile', 'profile-scoped-v1');",
    )?;
    transaction.commit()
}

fn migrate_turn_outcomes(db: &Connection) -> rusqlite::Result<()> {
    let transaction = db.unchecked_transaction()?;
    let legacy = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='claude_turn_outcomes')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS turn_outcomes (session TEXT NOT NULL, native TEXT NOT NULL,
            status TEXT NOT NULL, PRIMARY KEY (session, native));",
    )?;
    if legacy {
        transaction.execute_batch(
            "INSERT OR IGNORE INTO turn_outcomes (session, native, status)
                SELECT session, native, status FROM claude_turn_outcomes;
             DROP TABLE claude_turn_outcomes;",
        )?;
    }
    transaction.commit()
}

pub(crate) fn intent(value: &serde_json::Value) -> Vec<u8> {
    Sha256::digest(value.to_string().as_bytes()).to_vec()
}

impl Record {
    pub fn expired(&self) -> bool {
        self.deadline == 0 || self.deadline <= Utc::now().timestamp()
    }
}

fn compact_expired(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE operations SET intent=X'', deadline=0, receipt=NULL
         WHERE receipt IS NOT NULL AND deadline<=?1",
        [now],
    )?;
    Ok(())
}

fn query_until(deadline: i64) -> rusqlite::Result<UtcTimestamp> {
    let until =
        chrono::DateTime::from_timestamp(deadline, 0).ok_or(rusqlite::Error::InvalidQuery)?;
    UtcTimestamp::new(until.to_rfc3339_opts(SecondsFormat::Millis, true))
        .map_err(|_| rusqlite::Error::InvalidQuery)
}

fn encode_receipt(receipt: &OperationReceipt) -> rusqlite::Result<String> {
    serde_json::to_string(receipt).map_err(|_| rusqlite::Error::InvalidQuery)
}

fn secure_database_file(path: &Path) -> Result<(), StartupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() {
                    return Err(StartupError::State);
                }
                if metadata.mode() & 0o077 != 0 {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                        .map_err(|_| StartupError::State)?;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                OpenOptions::new()
                    .create_new(true)
                    .read(true)
                    .write(true)
                    .mode(0o600)
                    .open(path)
                    .map_err(|_| StartupError::State)?;
            }
            Err(_) => return Err(StartupError::State),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn secure_optional_sidecar(path: &Path) -> Result<(), StartupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() {
                    return Err(StartupError::State);
                }
                if metadata.mode() & 0o077 != 0 {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                        .map_err(|_| StartupError::State)?;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(StartupError::State),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn secure_directory(path: &Path) -> Result<(), StartupError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| StartupError::State)?;
    if !metadata.is_dir() {
        return Err(StartupError::State);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(StartupError::State);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_history_retains_identity_and_native_ids_are_scoped_to_profiles() {
        let path = std::env::temp_dir().join(format!("omuvo-profile-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let legacy = Connection::open(path.join("runtime.sqlite3")).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE metadata (name TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE sessions (id TEXT PRIMARY KEY, native TEXT NOT NULL UNIQUE);
             INSERT INTO sessions VALUES ('prior-session', 'shared-thread');",
            )
            .unwrap();
        legacy
            .execute(
                "INSERT INTO metadata VALUES ('agent-profile', ?1)",
                [r#"["codex","codex"]"#],
            )
            .unwrap();
        drop(legacy);

        let store = Store::open(&path).unwrap();
        let codex = Id::new("codex").unwrap();
        let claude = Id::new("claude").unwrap();
        let legacy_session = Id::new("prior-session").unwrap();
        assert_eq!(
            store.session(&codex, "shared-thread", None).unwrap(),
            legacy_session
        );
        let new_session = store.session(&claude, "shared-thread", None).unwrap();
        assert_ne!(new_session, legacy_session);
        assert_eq!(
            store.native(&legacy_session).unwrap(),
            Some((codex, "shared-thread".into()))
        );
        drop(store);

        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.native(&new_session).unwrap(),
            Some((claude, "shared-thread".into()))
        );
        drop(store);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn legacy_outcomes_survive_migration_and_mismatched_finalization_preserves_the_binding() {
        let path = std::env::temp_dir().join(format!("omuvo-turn-outcomes-{}", Uuid::new_v4()));
        let session = new_id();
        let turn = new_id();
        {
            let store = Store::open(&path).unwrap();
            store
                .db
                .execute_batch("ALTER TABLE turn_outcomes RENAME TO claude_turn_outcomes;")
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO claude_turn_outcomes VALUES (?1, ?2, ?3)",
                    params![session.as_str(), "legacy-turn", r#""stopped""#],
                )
                .unwrap();
        }

        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.observed_turn_status(&session, "legacy-turn").unwrap(),
            Some(TurnStatus::Stopped)
        );
        store.reserve_turn(&session, &turn).unwrap();
        store.bind_turn(&session, &turn, "native-turn").unwrap();
        assert!(
            store
                .finalize_observed_turn(&session, &new_id(), "native-turn", TurnStatus::Stopped)
                .is_err()
        );
        assert_eq!(
            store.active_turn(&session).unwrap(),
            Some((turn.as_str().to_owned(), Some("native-turn".into())))
        );
        assert_eq!(
            store.observed_turn_status(&session, "native-turn").unwrap(),
            None
        );
        store
            .finalize_observed_turn(&session, &turn, "native-turn", TurnStatus::Stopped)
            .unwrap();
        assert_eq!(store.active_turn(&session).unwrap(), None);
        assert_eq!(
            store.observed_turn_status(&session, "native-turn").unwrap(),
            Some(TurnStatus::Stopped)
        );
        drop(store);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn expired_receipts_compact_without_allowing_reuse() {
        let path = std::env::temp_dir().join(format!("omuvo-ledger-{}", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let operation = new_id();
        let details = OperationDetails {
            session_id: new_id(),
            turn_id: None,
            interaction_id: None,
        };
        let receipt = store
            .accept(
                "owner",
                operation.clone(),
                b"private intent",
                details.clone(),
            )
            .unwrap();
        store
            .db
            .execute("UPDATE operations SET deadline=1", [])
            .unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let record = store.get("owner", &operation).unwrap().unwrap();
        assert!(record.expired());
        assert!(record.intent.is_empty());
        assert!(record.receipt.details.is_none());
        assert!(store.update("owner", &receipt).is_err());
        assert!(
            store
                .accept(
                    "owner",
                    operation.clone(),
                    b"different intent",
                    details.clone()
                )
                .is_err()
        );
        assert!(store.get("observer", &operation).unwrap().is_none());
        assert!(
            store
                .accept("observer", operation, b"separate owner", details)
                .is_ok()
        );
        drop(store);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn tombstones_count_toward_the_durable_capacity() {
        let path = std::env::temp_dir().join(format!("omuvo-ledger-{}", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        store
            .db
            .execute(
                "WITH RECURSIVE ids(value) AS (
                    VALUES (1) UNION ALL SELECT value+1 FROM ids WHERE value<?1
                 ) INSERT INTO operations SELECT 'owner', value, X'', 0, NULL FROM ids",
                [MAX_OPERATION_IDS],
            )
            .unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let error = store
            .accept(
                "owner",
                new_id(),
                b"intent",
                OperationDetails {
                    session_id: new_id(),
                    turn_id: None,
                    interaction_id: None,
                },
            )
            .unwrap_err();
        assert_eq!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DiskFull)
        );
        assert!(
            store
                .get("owner", &Id::new("1").unwrap())
                .unwrap()
                .unwrap()
                .expired()
        );
        drop(store);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn unfinished_dispatch_is_preserved_as_unknown_under_original_principal() {
        let path = std::env::temp_dir().join(format!("omuvo-ledger-{}", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        assert!(matches!(Store::open(&path), Err(StartupError::StateInUse)));
        let operation = new_id();
        let session = new_id();
        let turn = new_id();
        let mut receipt = store
            .accept(
                "control",
                operation.clone(),
                b"intent",
                OperationDetails {
                    session_id: session.clone(),
                    turn_id: Some(turn.clone()),
                    interaction_id: None,
                },
            )
            .unwrap();
        receipt.status = OperationStatus::InProgress;
        store.reserve_turn(&session, &turn).unwrap();
        store.update("control", &receipt).unwrap();
        drop(store);

        let recovered = Store::open(&path).unwrap();
        let saved = recovered.get("control", &operation).unwrap().unwrap();
        assert_eq!(saved.receipt.status, OperationStatus::OutcomeUnknown);
        assert_eq!(saved.receipt.details, receipt.details);
        assert_eq!(saved.intent, b"intent");
        assert!(recovered.get("other", &operation).unwrap().is_none());
        assert!(
            recovered
                .accept(
                    "control",
                    operation,
                    b"new intent",
                    receipt.details.unwrap()
                )
                .is_err()
        );
        assert_eq!(
            recovered.active_turn(&session).unwrap(),
            Some((turn.as_str().into(), None))
        );
        let replacement = new_id();
        let stale = new_id();
        let mut next = recovered
            .accept(
                "control",
                new_id(),
                b"continuation intent",
                OperationDetails {
                    session_id: session.clone(),
                    turn_id: Some(replacement.clone()),
                    interaction_id: None,
                },
            )
            .unwrap();
        next.status = OperationStatus::InProgress;
        assert!(
            recovered
                .dispatch_recovery(&session, &stale, &replacement, "control", &next)
                .is_err()
        );
        recovered
            .bind_turn(&session, &turn, "native-before")
            .unwrap();
        assert!(
            recovered
                .dispatch_recovery(&session, &turn, &replacement, "wrong-owner", &next)
                .is_err()
        );
        assert_eq!(
            recovered.active_turn(&session).unwrap(),
            Some((turn.as_str().into(), Some("native-before".into())))
        );
        recovered
            .dispatch_recovery(&session, &turn, &replacement, "control", &next)
            .unwrap();
        assert!(
            recovered
                .dispatch_recovery(&session, &turn, &stale, "control", &next)
                .is_err()
        );
        assert_eq!(
            recovered
                .get("control", &next.operation_id)
                .unwrap()
                .unwrap()
                .receipt
                .status,
            OperationStatus::InProgress
        );
        assert_eq!(
            recovered
                .get("control", &receipt.operation_id)
                .unwrap()
                .unwrap()
                .receipt
                .status,
            OperationStatus::OutcomeUnknown
        );
        assert_eq!(
            recovered.turn_id(&session, "native-before").unwrap(),
            Some(turn)
        );
        assert_eq!(
            recovered.active_turn(&session).unwrap(),
            Some((replacement.as_str().into(), None))
        );
        drop(recovered);
        fs::remove_dir_all(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_private_tightens_legacy_mode_and_rejects_symlinks() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

        let path = std::env::temp_dir().join(format!("omuvo-db-mode-{}", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let db_path = path.join("runtime.sqlite3");
        assert_eq!(
            fs::symlink_metadata(&db_path).unwrap().mode() & 0o777,
            0o600
        );
        drop(store);

        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o644)).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(
            fs::symlink_metadata(&db_path).unwrap().mode() & 0o777,
            0o600
        );
        drop(store);

        let target = path.join("target.sqlite3");
        fs::rename(&db_path, &target).unwrap();
        symlink(&target, &db_path).unwrap();
        assert!(matches!(Store::open(&path), Err(StartupError::State)));
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn wal_mode_checkpoints_cleanly_and_ensure_sessions_batches_idempotently() {
        let path = std::env::temp_dir().join(format!("omuvo-wal-{}", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let mode: String = store
            .db
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        let p = Id::new("codex").unwrap();
        let ids = store
            .ensure_sessions(&[(&p, "n1"), (&p, "n2"), (&p, "n1")])
            .unwrap();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], ids[2]);
        assert_ne!(ids[0], ids[1]);
        let again = store.ensure_sessions(&[(&p, "n1"), (&p, "n2")]).unwrap();
        assert_eq!(again, vec![ids[0].clone(), ids[1].clone()]);
        drop(store);

        let reader = Connection::open(path.join("runtime.sqlite3")).unwrap();
        let count: u32 = reader
            .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
        drop(reader);
        fs::remove_dir_all(path).unwrap();
    }
}
