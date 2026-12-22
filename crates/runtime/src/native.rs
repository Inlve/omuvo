use std::{
    path::Path,
    time::{Duration, Instant},
};

use omuvo_agent_core::{Action, NativeSession, Profile};
use omuvo_claude_adapter::{Event as ClaudeEvent, History as ClaudeHistory};
use omuvo_codex_adapter::{
    Error as NativeError, Event as NativeEvent, InteractionResponse as NativeResponse, field,
    native_session, turn_status,
};
use omuvo_protocol::{
    Change, ClosureOutcome, Earlier, ErrorCode, ErrorReason, Id, Interaction, OperationStatus,
    SessionListParams, SessionListResult, SessionSummary, TextStatus, TimelineItem, Turn,
    TurnStatus, WireError,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    Runtime, Workspace,
    agents::{CLAUDE, CODEX, Error as AgentError, History},
    new_id, public_error, reason,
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
        let (mut sources, mut fresh) = if let Some(cursor) = params.cursor {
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
            (page.sources.clone(), page.fresh.clone())
        } else {
            let state = self.state();
            let mut fresh: Vec<_> = state
                .sessions
                .iter()
                .filter(|(_, session)| session.fresh && !archived)
                .map(|(id, _)| id.clone())
                .collect();
            fresh.sort_unstable_by(|left, right| right.as_str().cmp(left.as_str()));
            let sources = self
                .0
                .agents
                .iter()
                .filter(|agent| agent.profile.supports(Action::ListHistory))
                .map(|agent| (agent.profile.id.clone(), None))
                .collect::<std::collections::VecDeque<_>>();
            (sources, fresh)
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
        let mut failure = None;
        let mut fetched = false;
        for remaining_sources in (1..=sources.len()).rev() {
            let remaining = limit as usize - sessions.len();
            if remaining == 0 {
                break;
            }
            let Some((profile, cursor)) = sources.pop_front() else {
                break;
            };
            let agent = self.require_action(Some(&profile), Action::ListHistory)?;
            let budget = remaining.div_ceil(remaining_sources);
            let result = match agent
                .backend
                .list(archived, cursor.as_deref(), budget as u32)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            fetched = true;
            let state = self.state();
            for native in result.sessions.iter().take(budget) {
                let id = state
                    .store
                    .session(&profile, &native.id, None)
                    .map_err(storage_error)?;
                if sessions
                    .iter()
                    .any(|summary: &SessionSummary| summary.session_id == id)
                {
                    continue;
                }
                sessions.push(self.summary(&agent.profile, id, native, archived));
            }
            if let Some(next) = result
                .next_cursor
                .filter(|next| Some(next) != cursor.as_ref())
            {
                sources.push_back((profile, Some(next)));
            }
        }
        if !fetched
            && sessions.is_empty()
            && let Some(error) = failure
        {
            return Err(error.wire());
        }
        let mut state = self.state();
        let next_cursor = (!sources.is_empty() || !fresh.is_empty()).then(|| {
            let cursor = new_id();
            if state.pages.len() == MAX_PAGES {
                state.pages.pop_front();
            }
            state.pages.push_back(Page {
                cursor: cursor.clone(),
                principal: principal.to_owned(),
                archived,
                sources,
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
        let (profile, native) = {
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
        let agent = self.require_action(Some(&profile), Action::ReadHistory)?;
        let history = agent
            .backend
            .read(&native)
            .await
            .map_err(AgentError::wire)?;
        let codex_record;
        let record = match &history {
            History::Codex(result) => {
                codex_record = native_session(&result["thread"]);
                codex_record.as_ref()
            }
            History::Claude(history) => Some(&history.session),
        }
        .filter(|record| record.id == native)
        .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        let workspace = record
            .directory
            .as_deref()
            .and_then(|path| self.bind_workspace(path));
        let mut session = Session::new(
            native,
            self.summary(&agent.profile, id.clone(), record, false),
            workspace,
        );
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
        match &history {
            History::Codex(result) => {
                populate_history(&state.store, id, &mut session, &result["thread"])?
            }
            History::Claude(history) => populate_claude_history(
                &state.store,
                id,
                &mut session,
                history,
                active.as_ref().map(|(public, _)| public.as_str()),
            )?,
        }
        session.trim();
        if let Some((public_turn, native_turn)) = active {
            let identity_matches = if matches!(history, History::Claude(_)) {
                native_turn
                    .as_deref()
                    .is_none_or(|native| native == public_turn)
            } else {
                native_turn.is_some()
            };
            let verified = session.snapshot.turn.as_ref().is_some_and(|turn| {
                turn.turn_id.as_str() == public_turn && is_terminal(turn.status) && identity_matches
            });
            if verified {
                if native_turn.is_none() {
                    let public_id = Id::new(public_turn.clone())
                        .map_err(|_| public_error(ErrorCode::InternalError))?;
                    state
                        .store
                        .bind_turn(id, &public_id, &public_turn)
                        .map_err(storage_error)?;
                }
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

    pub(crate) fn bind_workspace(&self, path: &Path) -> Option<Workspace> {
        self.0.workspace.verify().ok()?;
        let candidate = Workspace::pin(path)?;
        candidate
            .path
            .starts_with(&self.0.workspace.path)
            .then_some(candidate)
    }

    pub(crate) fn summary(
        &self,
        profile: &Profile,
        id: Id,
        native: &NativeSession,
        archived: bool,
    ) -> SessionSummary {
        let title = native.title.as_deref().unwrap_or(profile.label);
        SessionSummary {
            session_id: id,
            profile_id: profile.id.clone(),
            agent_kind: profile.agent_kind.into(),
            title: cut(title, 384).into(),
            archived,
            created_at: native.created_at.clone(),
            updated_at: native.updated_at.clone(),
            workspace_id: None,
            workspace_label: None,
        }
    }

    pub(crate) async fn native_event(&self, event: NativeEvent) {
        match event {
            NativeEvent::Notification { method, params } => self.notification(&method, &params),
            NativeEvent::Request { id, method, params } => {
                if !self.open_interaction(id.clone(), &method, &params)
                    && let Some(adapter) = self.codex()
                {
                    let _ = adapter.respond(&id, NativeResponse::Reject).await;
                }
            }
            NativeEvent::InteractionResolved {
                id,
                thread_id,
                response_written,
            } => self.resolve_interaction(&thread_id, &id, response_written),
        }
    }

    pub(crate) fn claude_event(&self, event: ClaudeEvent) {
        let (native_session, native_turn) = match &event {
            ClaudeEvent::Started {
                session_id,
                turn_id,
            }
            | ClaudeEvent::Text {
                session_id,
                turn_id,
                ..
            }
            | ClaudeEvent::Finished {
                session_id,
                turn_id,
                ..
            }
            | ClaudeEvent::Unconfirmed {
                session_id,
                turn_id,
                ..
            } => (session_id, turn_id),
        };
        let Some(session_id) = self.session_id(CLAUDE, native_session) else {
            return;
        };
        let Ok(public_turn) = Id::new(native_turn.as_str()) else {
            return;
        };
        match event {
            ClaudeEvent::Started { turn_id, .. } => {
                self.confirm_start_for(&session_id, &turn_id, Some(&public_turn));
            }
            ClaudeEvent::Text { turn_id, text, .. } => {
                self.confirm_start_for(&session_id, &turn_id, Some(&public_turn));
                let mut state = self.state();
                let Some(session) = state.sessions.get_mut(&session_id) else {
                    return;
                };
                if !session.active.as_ref().is_some_and(|turn| {
                    turn.id == public_turn && turn.native.as_deref() == Some(turn_id.as_str())
                }) {
                    return;
                }
                let item = derived_id(&session_id, "claude-assistant", &turn_id);
                let mut changes = Vec::new();
                if !session
                    .snapshot
                    .timeline
                    .items
                    .iter()
                    .any(|entry| item_id(entry) == &item)
                {
                    changes.push(session.upsert(TimelineItem::Assistant {
                        item_id: item.clone(),
                        turn_id: public_turn,
                        text: String::new(),
                        status: TextStatus::Streaming,
                        truncated: false,
                    }));
                }
                if let Some(change) = append_item_delta(session, item, &text) {
                    changes.push(change);
                }
                if !changes.is_empty() {
                    state.commit(&session_id, changes, None);
                }
            }
            ClaudeEvent::Finished {
                turn_id, status, ..
            } => {
                self.confirm_start_for(&session_id, &turn_id, Some(&public_turn));
                self.complete_turn(&session_id, &turn_id, status);
            }
            ClaudeEvent::Unconfirmed { status, .. } => {
                self.unconfirmed_turn(&session_id, &public_turn, status);
            }
        }
    }

    pub(crate) fn claude_user_item(
        &self,
        session_id: &Id,
        turn_id: &Id,
        text: &str,
    ) -> TimelineItem {
        TimelineItem::User {
            item_id: derived_id(session_id, "claude-user", turn_id.as_str()),
            turn_id: turn_id.clone(),
            text: cut(text, 4096).to_owned(),
            status: TextStatus::Completed,
            truncated: text.len() > 4096,
        }
    }

    pub(crate) fn settle_claude_text(
        session: &mut Session,
        session_id: &Id,
        turn_id: &Id,
        status: TurnStatus,
    ) -> Option<Change> {
        let item = derived_id(session_id, "claude-assistant", turn_id.as_str());
        let entry = session
            .snapshot
            .timeline
            .items
            .iter_mut()
            .find(|entry| item_id(entry) == &item)?;
        if let TimelineItem::Assistant {
            status: item_status,
            ..
        } = entry
        {
            *item_status = claude_text_status(status);
        }
        Some(Change::ItemUpserted {
            item: entry.clone(),
        })
    }

    fn notification(&self, method: &str, params: &Value) {
        let Some(native) = field(params, "threadId") else {
            return;
        };
        let Some(session_id) = self.session_id(CODEX, native) else {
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
        let Some(session_id) = self.session_id(CODEX, thread) else {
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
        let Some(session_id) = self.session_id(CODEX, thread) else {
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

    pub(crate) fn native_disconnected(&self, profile: &str) {
        let ids: Vec<Id> = self
            .state()
            .sessions
            .iter()
            .filter(|(_, session)| session.snapshot.session.profile_id.as_str() == profile)
            .map(|(id, _)| id.clone())
            .collect();
        for session in ids {
            self.lose_turn(&session);
        }
    }

    fn session_id(&self, profile: &str, native: &str) -> Option<Id> {
        self.state()
            .sessions
            .iter()
            .find(|(_, session)| {
                session.snapshot.session.profile_id.as_str() == profile && session.native == native
            })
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
                    Some((
                        id,
                        session.snapshot.session.profile_id.clone(),
                        session.native.clone(),
                        release,
                        true,
                    ))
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
                Some((
                    id.clone(),
                    session.snapshot.session.profile_id.clone(),
                    session.native.clone(),
                    release,
                    false,
                ))
            }));
            releases
        };
        for (id, profile, native, release, unsubscribe) in releases {
            let runtime = self.clone();
            tokio::spawn(async move {
                let Some(agent) = runtime.agent(profile.as_str()) else {
                    return;
                };
                let released = agent.backend.released(&native, unsubscribe).await;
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

fn append_item_delta(session: &mut Session, id: Id, delta: &str) -> Option<Change> {
    let item = session
        .snapshot
        .timeline
        .items
        .iter_mut()
        .find(|item| item_id(item) == &id)?;
    let TimelineItem::Assistant {
        text, truncated, ..
    } = item
    else {
        return None;
    };
    let additional = cut(delta, 4096usize.saturating_sub(text.len()));
    let became_truncated = !*truncated && additional.len() < delta.len();
    *truncated |= became_truncated;
    if additional.is_empty() && !became_truncated {
        return None;
    }
    text.push_str(additional);
    Some(Change::ItemTextAppended {
        item_id: id,
        text: additional.into(),
        truncated: *truncated,
    })
}

fn claude_text_status(status: TurnStatus) -> TextStatus {
    match status {
        TurnStatus::Completed => TextStatus::Completed,
        TurnStatus::Stopped => TextStatus::Cancelled,
        TurnStatus::Failed => TextStatus::Failed,
        _ => TextStatus::Unknown,
    }
}

fn populate_claude_history(
    store: &crate::store::Store,
    session_id: &Id,
    session: &mut Session,
    history: &ClaudeHistory,
    active_public_turn: Option<&str>,
) -> Result<()> {
    session.snapshot.timeline.earlier = if history.earlier {
        Earlier::Omitted
    } else {
        Earlier::None
    };
    for turn in &history.turns {
        let status = store
            .claude_turn_status(session_id, &turn.id)
            .map_err(storage_error)?
            .unwrap_or(turn.status);
        let public = if active_public_turn == Some(turn.id.as_str()) {
            Id::new(turn.id.clone()).map_err(|_| public_error(ErrorCode::InternalError))?
        } else {
            store
                .turn_id(session_id, &turn.id)
                .map_err(storage_error)?
                .unwrap_or_else(|| derived_id(session_id, "turn", &turn.id))
        };
        if let Some(text) = &turn.user {
            session.upsert(TimelineItem::User {
                item_id: derived_id(session_id, "claude-user", &turn.id),
                turn_id: public.clone(),
                text: cut(text, 4096).into(),
                status: TextStatus::Completed,
                truncated: text.len() > 4096,
            });
        }
        if let Some(text) = &turn.assistant {
            session.upsert(TimelineItem::Assistant {
                item_id: derived_id(session_id, "claude-assistant", &turn.id),
                turn_id: public.clone(),
                text: cut(text, 4096).into(),
                status: claude_text_status(status),
                truncated: text.len() > 4096,
            });
        }
        session.snapshot.turn = Some(Turn {
            turn_id: public,
            status,
            failure_code: failure_code(status),
        });
    }
    Ok(())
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

fn matches_native_turn(turn: &crate::state::ActiveTurn, value: &Value) -> bool {
    turn.native
        .as_deref()
        .zip(field(value, "turnId"))
        .is_some_and(|(active, received)| active == received)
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
