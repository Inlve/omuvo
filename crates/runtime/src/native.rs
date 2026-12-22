use std::{
    path::Path,
    time::{Duration, Instant},
};

use chrono::{DateTime, SecondsFormat};
use omuvo_codex_adapter::{
    Error as NativeError, Event as NativeEvent, InteractionResponse as NativeResponse,
};
use omuvo_protocol::{
    Change, ClosureOutcome, Earlier, ErrorCode, ErrorReason, Id, Interaction, OperationStatus,
    SessionListParams, SessionListResult, SessionSummary, TextStatus, TimelineItem, Turn,
    TurnStatus, UtcTimestamp, WireError,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    Runtime, Workspace, new_id, public_error, reason,
    state::{Page, Pending, Result, Session, item_id},
    storage_error,
};

const MAX_PAGE_SIZE: u64 = 32;
const MAX_PAGES: usize = 128;
const LEASE_IDLE: Duration = Duration::from_secs(60);
const LEASE_RECHECK: Duration = Duration::from_secs(2);
const MAX_LEASE_CHECKS: u8 = 6;
const MAX_IDLE_LEASES: usize = 8;
const MAX_INTERACTIONS: usize = 4;
const MAX_INTERACTION_BYTES: usize = 5_000;

impl Runtime {
    pub(crate) async fn list(
        &self,
        principal: &str,
        params: SessionListParams,
    ) -> Result<SessionListResult> {
        let archived = params.archived.unwrap_or(false);
        let limit = params.limit.map_or(MAX_PAGE_SIZE, |limit| limit.get());
        if limit > MAX_PAGE_SIZE {
            return Err(public_error(ErrorCode::InvalidRequest));
        }
        let (cursor, mut fresh) = if let Some(cursor) = params.cursor {
            let state = self.state();
            let page = state
                .pages
                .iter()
                .find(|page| {
                    page.cursor == cursor
                        && page.principal == principal
                        && page.archived == archived
                })
                .ok_or_else(|| reason(ErrorReason::InvalidCursor))?;
            (page.native.clone(), page.fresh.clone())
        } else {
            let state = self.state();
            let mut fresh: Vec<_> = state
                .sessions
                .iter()
                .filter(|(_, session)| session.fresh && !archived)
                .map(|(id, _)| id.clone())
                .collect();
            fresh.sort_unstable_by(|left, right| right.as_str().cmp(left.as_str()));
            (None, fresh)
        };
        let mut sessions = Vec::new();
        {
            let state = self.state();
            for id in fresh.drain(..fresh.len().min(limit as usize)) {
                if let Some(session) = state.sessions.get(&id) {
                    sessions.push(session.snapshot.session.clone());
                }
            }
        }
        let remaining = limit as usize - sessions.len();
        let result = if remaining > 0 {
            Some(
                self.0
                    .adapter
                    .list(archived, cursor.as_deref(), remaining as u32)
                    .await
                    .map_err(native_error)?,
            )
        } else {
            None
        };
        let mut state = self.state();
        if let Some(result) = &result {
            for thread in result["data"]
                .as_array()
                .ok_or_else(|| reason(ErrorReason::AgentUnavailable))?
                .iter()
                .take(remaining)
            {
                let native =
                    field(thread, "id").ok_or_else(|| reason(ErrorReason::AgentUnavailable))?;
                let id = state.store.session(native, None).map_err(storage_error)?;
                if sessions
                    .iter()
                    .any(|summary: &SessionSummary| summary.session_id == id)
                {
                    continue;
                }
                sessions.push(summary(id, thread, archived));
            }
        }
        let native = result
            .as_ref()
            .and_then(|result| field(result, "nextCursor"))
            .map(str::to_owned);
        let next_cursor = (result.is_none() || native.is_some()).then(|| {
            let cursor = new_id();
            if state.pages.len() == MAX_PAGES {
                state.pages.pop_front();
            }
            state.pages.push_back(Page {
                cursor: cursor.clone(),
                principal: principal.to_owned(),
                archived,
                native,
                fresh,
            });
            cursor
        });
        Ok(SessionListResult {
            sessions,
            next_cursor,
        })
    }

    pub(crate) async fn load(&self, id: &Id) -> Result<()> {
        let native = {
            let mut state = self.state();
            if let Some(session) = state.sessions.get_mut(id) {
                session.last_access = Instant::now();
                return Ok(());
            }
            state
                .store
                .native(id)
                .map_err(storage_error)?
                .ok_or_else(|| reason(ErrorReason::SessionMissing))?
        };
        let result = match self.0.adapter.read(&native, true).await {
            Ok(result) => result,
            Err(NativeError::NativeRejected { .. }) => self
                .0
                .adapter
                .read(&native, false)
                .await
                .map_err(native_error)?,
            Err(error) => return Err(native_error(error)),
        };
        let thread = &result["thread"];
        if field(thread, "id") != Some(native.as_str()) {
            return Err(reason(ErrorReason::SessionMissing));
        }
        let workspace = field(thread, "cwd").and_then(|raw| self.bind_workspace(raw));
        let mut session = Session::new(native, summary(id.clone(), thread, false), workspace);
        let mut state = self.state();
        if state.sessions.contains_key(id) {
            return Ok(());
        }
        state.cache_slot()?;
        if let Some(workspace) = session.workspace.as_ref()
            && !state
                .store
                .bind_workspace(id, &workspace.identity())
                .map_err(storage_error)?
        {
            session.workspace = None;
            session.workspace_changed = true;
        }
        let active = state.store.active_turn(id).map_err(storage_error)?;
        populate_history(&state.store, id, &mut session, thread)?;
        if let Some((public_turn, native_turn)) = active {
            let verified = session.snapshot.turn.as_ref().is_some_and(|turn| {
                turn.turn_id.as_str() == public_turn
                    && is_terminal(turn.status)
                    && native_turn.is_some()
            });
            if verified {
                state.store.release_turn(id).map_err(storage_error)?;
            } else {
                session.snapshot.turn = Some(Turn {
                    turn_id: Id::new(public_turn)
                        .map_err(|_| public_error(ErrorCode::InternalError))?,
                    status: TurnStatus::Unknown,
                    failure_code: None,
                });
            }
        }
        state.sessions.insert(id.clone(), session);
        Ok(())
    }

    pub(crate) fn bind_workspace(&self, raw: &str) -> Option<Workspace> {
        self.0.workspace.verify().ok()?;
        let candidate = Workspace::pin(Path::new(raw))?;
        candidate
            .path
            .starts_with(&self.0.workspace.path)
            .then_some(candidate)
    }

    pub(crate) async fn native_event(&self, event: NativeEvent) {
        match event {
            NativeEvent::Notification { method, params } => self.notification(&method, &params),
            NativeEvent::Request { id, method, params } => {
                if !self.open_interaction(id.clone(), &method, &params) {
                    let _ = self.0.adapter.respond(&id, NativeResponse::Reject).await;
                }
            }
            NativeEvent::InteractionResolved {
                id,
                thread_id,
                response_written,
            } => self.resolve_interaction(&thread_id, &id, response_written),
        }
    }

    fn notification(&self, method: &str, params: &Value) {
        let Some(native) = field(params, "threadId") else {
            return;
        };
        let Some(session_id) = self.session_id(native) else {
            return;
        };
        match method {
            "turn/started" => {
                if let Some(native_turn) = field(&params["turn"], "id") {
                    self.confirm_start(&session_id, native_turn);
                }
            }
            "turn/completed" => {
                if let (Some(native_turn), Some(status)) =
                    (field(&params["turn"], "id"), turn_status(&params["turn"]))
                {
                    self.complete_turn(&session_id, native_turn, status);
                }
            }
            "item/started" | "item/completed" => {
                let mut state = self.state();
                let Some(session) = state.sessions.get_mut(&session_id) else {
                    return;
                };
                let Some(turn) = session
                    .active
                    .as_ref()
                    .filter(|turn| matches_native_turn(turn, params))
                else {
                    return;
                };
                let fallback = if method == "item/started" {
                    TextStatus::Streaming
                } else {
                    TextStatus::Completed
                };
                let Some(item) = project_item(&session_id, &turn.id, &params["item"], fallback)
                else {
                    return;
                };
                let update = session.upsert(item);
                state.commit(&session_id, vec![update], None);
            }
            "item/agentMessage/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/plan/delta"
            | "item/commandExecution/outputDelta" => {
                self.append_delta(&session_id, params);
            }
            "thread/closed" => {
                let mut state = self.state();
                if let Some(session) = state
                    .sessions
                    .get_mut(&session_id)
                    .filter(|session| session.active.is_none() && session.lease_releasing)
                {
                    finish_release(session);
                }
            }
            _ => {}
        }
    }

    fn append_delta(&self, session_id: &Id, params: &Value) {
        let (Some(native_item), Some(delta)) = (field(params, "itemId"), field(params, "delta"))
        else {
            return;
        };
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        let Some(turn) = session
            .active
            .as_ref()
            .filter(|turn| matches_native_turn(turn, params))
        else {
            return;
        };
        let id = derived_id(session_id, "item", native_item);
        let Some(item) = session
            .snapshot
            .timeline
            .items
            .iter_mut()
            .find(|item| item_id(item) == &id)
        else {
            return;
        };
        let public_turn = &turn.id;
        let (text, truncated) = match item {
            TimelineItem::Assistant {
                turn_id,
                text,
                truncated,
                ..
            }
            | TimelineItem::ReasoningSummary {
                turn_id,
                text,
                truncated,
                ..
            }
            | TimelineItem::Plan {
                turn_id,
                text,
                truncated,
                ..
            } if turn_id == public_turn => (text, truncated),
            TimelineItem::Tool {
                turn_id,
                text: Some(text),
                truncated,
                ..
            } if turn_id == public_turn => (text, truncated),
            _ => return,
        };
        let additional = cut(delta, 4096usize.saturating_sub(text.len()));
        let became_truncated = !*truncated && additional.len() < delta.len();
        *truncated |= became_truncated;
        if additional.is_empty() && !became_truncated {
            return;
        }
        text.push_str(additional);
        let changed = Change::ItemTextAppended {
            item_id: id,
            text: additional.into(),
            truncated: *truncated,
        };
        state.commit(session_id, vec![changed], None);
    }

    fn open_interaction(
        &self,
        native_request: omuvo_codex_adapter::RequestId,
        method: &str,
        params: &Value,
    ) -> bool {
        let Some(thread) = field(params, "threadId") else {
            return false;
        };
        let Some(session_id) = self.session_id(thread) else {
            return false;
        };
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(&session_id) else {
            return false;
        };
        let Some(turn) = session
            .active
            .as_ref()
            .filter(|turn| matches_native_turn(turn, params))
        else {
            return false;
        };
        if session.interactions.len() >= MAX_INTERACTIONS {
            return false;
        }
        let id = new_id();
        let Some(mut projection) =
            omuvo_codex_adapter::project_interaction(method, params, id.as_str())
        else {
            return false;
        };
        match &mut projection {
            Interaction::Approval { turn_id, .. } | Interaction::Input { turn_id, .. } => {
                *turn_id = turn.id.clone()
            }
        }
        if serde_json::to_vec(&projection).map_or(true, |bytes| bytes.len() > MAX_INTERACTION_BYTES)
        {
            return false;
        }
        session.snapshot.interactions.push(projection.clone());
        session.interactions.insert(
            id,
            Pending {
                projection: projection.clone(),
                native: native_request,
                dispatching: None,
            },
        );
        state.commit(
            &session_id,
            vec![Change::InteractionOpened {
                interaction: projection,
            }],
            None,
        );
        true
    }

    fn resolve_interaction(
        &self,
        thread: &str,
        native: &omuvo_codex_adapter::RequestId,
        response_written: bool,
    ) {
        let Some(session_id) = self.session_id(thread) else {
            return;
        };
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(&session_id) else {
            return;
        };
        let id = session
            .interactions
            .iter()
            .find(|(_, pending)| &pending.native == native)
            .map(|(id, _)| id.clone());
        let Some(id) = id else {
            return;
        };
        let Some(pending) = session.interactions.remove(&id) else {
            return;
        };
        session
            .snapshot
            .interactions
            .retain(|interaction| interaction_id(interaction) != &id);
        let (recipient, operation_id, outcome) = if let Some(mut operation) = pending.dispatching {
            let outcome = if response_written {
                operation.receipt.status = OperationStatus::Succeeded;
                ClosureOutcome::Responded
            } else {
                operation.receipt.status = OperationStatus::Failed;
                operation.receipt.error = Some(reason(ErrorReason::InteractionClosed));
                ClosureOutcome::Withdrawn
            };
            let _ = state.store.update(&operation.principal, &operation.receipt);
            (
                Some(operation.principal),
                Some(operation.receipt.operation_id),
                outcome,
            )
        } else {
            (None, None, ClosureOutcome::Withdrawn)
        };
        state.commit(
            &session_id,
            vec![Change::InteractionClosed {
                interaction_id: id,
                outcome,
                operation_id,
            }],
            recipient,
        );
    }

    pub(crate) fn native_disconnected(&self) {
        let ids: Vec<Id> = self.state().sessions.keys().cloned().collect();
        for session in ids {
            self.lose_turn(&session);
        }
    }

    fn session_id(&self, native: &str) -> Option<Id> {
        self.state()
            .sessions
            .iter()
            .find(|(_, session)| session.native == native)
            .map(|(id, _)| id.clone())
    }

    pub(crate) fn reap_leases(&self) {
        let releases = {
            let mut state = self.state();
            let mut idle: Vec<_> = state
                .sessions
                .iter()
                .filter_map(|(id, session)| {
                    (session.loaded
                        && !session.fresh
                        && session.active.is_none()
                        && !session.lease_releasing
                        && !session.preparing
                        && !session
                            .snapshot
                            .turn
                            .as_ref()
                            .is_some_and(|turn| turn.status == TurnStatus::Unknown))
                    .then_some(session.last_write.map(|last| (last, id.clone())))
                    .flatten()
                })
                .collect();
            idle.sort_unstable_by_key(|(last, _)| *last);
            let excess = idle.len().saturating_sub(MAX_IDLE_LEASES);
            let mut releases = idle
                .into_iter()
                .enumerate()
                .filter_map(|(index, (last, id))| {
                    if index >= excess && last.elapsed() < LEASE_IDLE {
                        return None;
                    }
                    let session = state.sessions.get_mut(&id)?;
                    let release = new_id();
                    session.lease_releasing = true;
                    session.lease_release_id = Some(release.clone());
                    session.lease_checking = true;
                    session.lease_checks = 1;
                    Some((id, session.native.clone(), release, true))
                })
                .collect::<Vec<_>>();
            releases.extend(state.sessions.iter_mut().filter_map(|(id, session)| {
                if !session.lease_releasing
                    || session.lease_checking
                    || session.lease_checks >= MAX_LEASE_CHECKS
                    || session
                        .last_write
                        .is_some_and(|last| last.elapsed() < LEASE_RECHECK)
                {
                    return None;
                }
                let release = session.lease_release_id.clone()?;
                session.lease_checking = true;
                session.lease_checks += 1;
                Some((id.clone(), session.native.clone(), release, false))
            }));
            releases
        };
        for (id, native, release, unsubscribe) in releases {
            let runtime = self.clone();
            tokio::spawn(async move {
                let already_unloaded = unsubscribe
                    && runtime
                        .0
                        .adapter
                        .release(&native)
                        .await
                        .is_ok_and(|result| result["status"] == "notLoaded");
                let released =
                    already_unloaded || runtime.0.adapter.is_loaded(&native).await == Ok(false);
                let mut state = runtime.state();
                if let Some(session) = state
                    .sessions
                    .get_mut(&id)
                    .filter(|session| session.lease_release_id.as_ref() == Some(&release))
                {
                    if released {
                        finish_release(session);
                    }
                    session.lease_checking = false;
                    session.last_write = Some(Instant::now());
                }
            });
        }
    }
}

fn finish_release(session: &mut Session) {
    session.loaded = false;
    session.lease_releasing = false;
    session.lease_release_id = None;
    session.lease_checking = false;
    session.lease_checks = 0;
}

fn populate_history(
    store: &crate::store::Store,
    session_id: &Id,
    session: &mut Session,
    thread: &Value,
) -> Result<()> {
    let Some(turns) = thread["turns"].as_array() else {
        return Ok(());
    };
    if turns.is_empty() {
        return Ok(());
    }
    session.snapshot.timeline.earlier = if turns.len() > 16 {
        Earlier::Omitted
    } else {
        Earlier::Unknown
    };
    for native in &turns[turns.len().saturating_sub(16)..] {
        let Some(native_id) = field(native, "id") else {
            continue;
        };
        let public = store
            .turn_id(session_id, native_id)
            .map_err(storage_error)?
            .unwrap_or_else(|| derived_id(session_id, "turn", native_id));
        let status = turn_status(native).unwrap_or(TurnStatus::Unknown);
        session.snapshot.turn = Some(Turn {
            turn_id: public.clone(),
            status,
            failure_code: failure_code(status),
        });
        if let Some(items) = native["items"].as_array() {
            if items.len() > 64 {
                session.snapshot.timeline.earlier = Earlier::Omitted;
            }
            for item in &items[items.len().saturating_sub(64)..] {
                if let Some(projected) =
                    project_item(session_id, &public, item, TextStatus::Completed)
                {
                    session.upsert(projected);
                }
            }
        }
        session.trim();
    }
    Ok(())
}

fn project_item(
    session: &Id,
    turn: &Id,
    native: &Value,
    fallback: TextStatus,
) -> Option<TimelineItem> {
    let id = derived_id(session, "item", field(native, "id")?);
    let mut projection =
        omuvo_codex_adapter::project_item_with_status(native, turn.as_str(), fallback)?;
    match &mut projection {
        TimelineItem::User {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Assistant {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::ReasoningSummary {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Plan {
            item_id,
            text,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(text, 4096, truncated);
        }
        TimelineItem::Tool {
            item_id,
            text,
            title,
            tool_kind,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(title, 256, truncated);
            trim_text(tool_kind, 128, truncated);
            if let Some(text) = text {
                trim_text(text, 4096, truncated);
            }
        }
        TimelineItem::Diff {
            item_id,
            text,
            path_label,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(text, 4096, truncated);
            *path_label = None;
        }
        TimelineItem::Attachment {
            item_id,
            label,
            media_type,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(label, 256, truncated);
            if let Some(media_type) = media_type {
                trim_text(media_type, 128, truncated);
            }
        }
        TimelineItem::Unknown {
            item_id,
            label,
            truncated,
            ..
        } => {
            *item_id = id;
            if let Some(label) = label {
                trim_text(label, 256, truncated);
            }
        }
    }
    Some(projection)
}

fn trim_text(text: &mut String, bytes: usize, truncated: &mut bool) {
    if text.len() > bytes {
        *truncated = true;
        text.truncate(text.floor_char_boundary(bytes));
    }
}

pub(crate) fn summary(id: Id, thread: &Value, archived: bool) -> SessionSummary {
    let title = field(thread, "name")
        .or_else(|| field(thread, "preview"))
        .unwrap_or("Codex");
    SessionSummary {
        session_id: id,
        profile_id: Id::new("codex").expect("nonempty profile"),
        agent_kind: "codex".into(),
        title: cut(title, 384).into(),
        archived,
        created_at: timestamp(thread.get("createdAt")),
        updated_at: timestamp(thread.get("updatedAt")),
        workspace_id: None,
        workspace_label: None,
    }
}

fn timestamp(value: Option<&Value>) -> Option<UtcTimestamp> {
    let date = DateTime::from_timestamp(value?.as_i64()?, 0)?;
    UtcTimestamp::new(date.to_rfc3339_opts(SecondsFormat::Millis, true)).ok()
}

fn derived_id(session: &Id, domain: &str, native: &str) -> Id {
    let mut digest = Sha256::new();
    digest.update(session.as_str().as_bytes());
    digest.update(domain.as_bytes());
    digest.update(native.as_bytes());
    Id::new(format!("{:x}", digest.finalize())).expect("digest is nonempty")
}

fn cut(value: &str, bytes: usize) -> &str {
    &value[..value.floor_char_boundary(bytes.min(value.len()))]
}

pub(crate) fn field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().filter(|value| !value.is_empty())
}

fn matches_native_turn(turn: &crate::state::ActiveTurn, value: &Value) -> bool {
    turn.native
        .as_deref()
        .zip(field(value, "turnId"))
        .is_some_and(|(active, received)| active == received)
}

pub(crate) fn turn_status(turn: &Value) -> Option<TurnStatus> {
    Some(match field(turn, "status")? {
        "inProgress" => TurnStatus::Running,
        "completed" => TurnStatus::Completed,
        "interrupted" => TurnStatus::Stopped,
        "failed" => TurnStatus::Failed,
        _ => TurnStatus::Unknown,
    })
}

pub(crate) fn is_terminal(status: TurnStatus) -> bool {
    matches!(
        status,
        TurnStatus::Completed | TurnStatus::Stopped | TurnStatus::Failed
    )
}

pub(crate) fn failure_code(status: TurnStatus) -> Option<ErrorCode> {
    (status == TurnStatus::Failed).then_some(ErrorCode::InternalError)
}

pub(crate) fn interaction_id(interaction: &Interaction) -> &Id {
    match interaction {
        Interaction::Approval { interaction_id, .. }
        | Interaction::Input { interaction_id, .. } => interaction_id,
    }
}

pub(crate) fn native_error(error: NativeError) -> WireError {
    match error {
        NativeError::Busy => public_error(ErrorCode::ResourceExhausted),
        NativeError::InvalidRequest => public_error(ErrorCode::InvalidRequest),
        NativeError::NativeRejected { code: -32601 } => {
            reason(ErrorReason::AgentCapabilityUnavailable)
        }
        _ => reason(ErrorReason::AgentUnavailable),
    }
}
