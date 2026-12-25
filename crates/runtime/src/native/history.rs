use std::{collections::HashMap, path::Path, time::Instant};

use omuvo_agent_core::{Action, NativeHistory, NativeSession, Profile, reported_model};
use omuvo_protocol::{
    Change, Earlier, ErrorCode, ErrorReason, Id, SessionListParams, SessionListResult,
    SessionSnapshot, SessionSummary, TimelineItem, Turn, TurnStatus,
};

use super::projection::{
    cut, failure_code, history_turn, is_terminal, project_history_item, same_turn_context,
};
use crate::{
    Runtime, Workspace,
    agents::Error as AgentError,
    new_id, public_error, reason,
    state::{Page, Result, Session, item_id},
    storage_error,
};

const MAX_PAGE_SIZE: u64 = 32;
const MAX_PAGES: usize = 128;
const MAX_NATIVE_PAGES_PER_SOURCE: usize = 8;

impl Runtime {
    pub(crate) async fn list(
        &self,
        principal: &str,
        params: SessionListParams,
        include_unavailable: bool,
    ) -> Result<(SessionListResult, Vec<Id>)> {
        self.0.workspace.verify()?;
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
                .filter(|(_, session)| session.fresh && !archived && self.can_read_cached(session))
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
                if let Some(session) = state.sessions.get(&id).filter(|s| self.can_read_cached(s)) {
                    sessions.push(session.snapshot.session.clone());
                }
            }
        }
        let mut failure = None;
        let mut failed_profiles = Vec::new();
        let mut fetched = false;
        let total_sources = sources.len();
        let mut queued = Vec::with_capacity(total_sources);
        while let Some(item) = sources.pop_front() {
            queued.push(item);
        }
        // Pre-dispatch the first page for each eligible source concurrently so multiple
        // adapters list in parallel while results are still processed in deterministic order.
        let initial_remaining = (limit as usize).saturating_sub(sessions.len());
        type PrefetchEntry = (
            u64,
            HashMap<String, (Id, (Id, u64))>,
            std::result::Result<omuvo_agent_core::NativeSessionPage, AgentError>,
        );
        let mut prefetched: Vec<Option<PrefetchEntry>> = (0..queued.len()).map(|_| None).collect();
        let mut join_set = tokio::task::JoinSet::new();
        let mut source_bindings = Vec::with_capacity(queued.len());
        for (idx, (profile, cursor)) in queued.iter().enumerate() {
            let Some(agent) = self.agent(profile.as_str()) else {
                source_bindings.push(None);
                continue;
            };
            let binding = match agent.binding() {
                Ok(binding) => binding,
                Err(error) => {
                    source_bindings.push(Some(Err(error)));
                    continue;
                }
            };
            source_bindings.push(Some(Ok(binding.clone())));
            // Guarantee prefetch_limit <= wanted regardless of how many items earlier sources return.
            let prefetch_limit = if idx == 0 {
                initial_remaining.div_ceil(total_sources)
            } else {
                initial_remaining / total_sources
            };
            if prefetch_limit > 0 {
                let (history_request, cached) = {
                    let mut state = self.state();
                    let history_request = state.next_history_request();
                    let cached = state
                        .sessions
                        .iter()
                        .filter(|(_, session)| {
                            session.snapshot.session.profile_id == *profile
                                && !session.retains_projection()
                        })
                        .map(|(id, session)| {
                            (
                                session.native.clone(),
                                (id.clone(), session.history_anchor()),
                            )
                        })
                        .collect::<HashMap<_, _>>();
                    (history_request, cached)
                };
                let cursor = cursor.clone();
                let backend = binding.backend.clone();
                join_set.spawn(async move {
                    let result = backend
                        .list(archived, cursor.as_deref(), prefetch_limit as u32)
                        .await;
                    (idx, (history_request, cached, result))
                });
            }
        }
        while let Some(Ok((idx, entry))) = join_set.join_next().await {
            prefetched[idx] = Some(entry);
        }
        for (idx, (profile, mut cursor)) in queued.into_iter().enumerate() {
            let remaining_sources = total_sources - idx;
            let remaining = limit as usize - sessions.len();
            if remaining == 0 {
                sources.push_back((profile, cursor));
                continue;
            }
            let Some(agent) = self.agent(profile.as_str()) else {
                continue;
            };
            let binding = match source_bindings[idx].take() {
                Some(Ok(binding)) => binding,
                Some(Err(error)) => {
                    failure = Some(AgentError::Failed(error));
                    failed_profiles.push(profile);
                    continue;
                }
                None => continue,
            };
            let budget = remaining.div_ceil(remaining_sources);
            let original_count = sessions.len();
            let mut visited = std::collections::HashSet::new();
            let mut first_prefetch = prefetched[idx].take();
            for _ in 0..MAX_NATIVE_PAGES_PER_SOURCE {
                if !visited.insert(cursor.clone()) {
                    break;
                }
                let wanted = budget - (sessions.len() - original_count);
                let (history_request, cached, result) =
                    if let Some((history_request, cached, result)) = first_prefetch.take() {
                        (history_request, cached, result)
                    } else {
                        let (history_request, cached) = {
                            let mut state = self.state();
                            let history_request = state.next_history_request();
                            let cached = state
                                .sessions
                                .iter()
                                .filter(|(_, session)| {
                                    session.snapshot.session.profile_id == profile
                                        && !session.retains_projection()
                                })
                                .map(|(id, session)| {
                                    (
                                        session.native.clone(),
                                        (id.clone(), session.history_anchor()),
                                    )
                                })
                                .collect::<HashMap<_, _>>();
                            (history_request, cached)
                        };
                        let result = binding
                            .backend
                            .list(archived, cursor.as_deref(), wanted as u32)
                            .await;
                        (history_request, cached, result)
                    };
                let mut state = self.state();
                let result = if agent.is_current(binding.generation) {
                    result
                } else {
                    Err(AgentError::Failed(reason(ErrorReason::AgentUnavailable)))
                };
                let page = match result {
                    Ok(page) => page,
                    Err(error) => {
                        failure = Some(error);
                        failed_profiles.push(profile.clone());
                        cursor = None;
                        break;
                    }
                };
                fetched = true;
                let page_entries: Vec<_> = page
                    .sessions
                    .iter()
                    .take(wanted)
                    .map(|native| {
                        let observed = self.observed_history_workspace(native);
                        let authorized = observed
                            .as_ref()
                            .filter(|workspace| self.0.workspace.contains(workspace))
                            .cloned();
                        (native, observed, authorized)
                    })
                    .collect();
                let batch_keys: Vec<_> = page_entries
                    .iter()
                    .filter(|(_, _, authorized)| authorized.is_some())
                    .map(|(native, _, _)| (&profile, native.id.as_str()))
                    .collect();
                let mut resolved_ids = state
                    .store
                    .ensure_sessions(&batch_keys)
                    .map_err(storage_error)?
                    .into_iter();
                for (native, observed, authorized) in page_entries {
                    if let Some((id, anchor)) = cached.get(&native.id)
                        && let Some(session) = state.sessions.get_mut(id).filter(|session| {
                            !session.retains_projection()
                                && session.matches_history_request(anchor, history_request)
                                && history_request > session.history_scope_seen_at
                        })
                    {
                        session.history_scope_seen_at = history_request;
                        if authorized.is_none() {
                            session.history_observed_at = history_request;
                            if !std::mem::replace(&mut session.history_out_of_scope, true) {
                                state.publish_activity(id);
                            }
                        }
                    }
                    let Some(workspace) = authorized else {
                        if let Some(id) = state
                            .store
                            .known_session(&profile, &native.id)
                            .map_err(storage_error)?
                        {
                            self.observe_history_scope(
                                &mut state,
                                &id,
                                history_request,
                                observed.as_ref(),
                                None,
                            )?;
                        }
                        continue;
                    };
                    let id = resolved_ids
                        .next()
                        .ok_or_else(|| public_error(ErrorCode::InternalError))?;
                    self.observe_history_scope(
                        &mut state,
                        &id,
                        history_request,
                        Some(&workspace),
                        Some(&workspace),
                    )?;
                    if !sessions
                        .iter()
                        .any(|summary: &SessionSummary| summary.session_id == id)
                    {
                        sessions.push(self.summary(&agent.profile, id, native, archived));
                    }
                }
                cursor = page
                    .next_cursor
                    .filter(|next| !visited.contains(&Some(next.clone())));
                if cursor.is_none() || sessions.len() - original_count == budget {
                    break;
                }
            }
            if let Some(next) = cursor {
                sources.push_back((profile, Some(next)));
            }
        }
        if !include_unavailable
            && !fetched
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
        Ok((
            SessionListResult {
                sessions,
                next_cursor,
                profile_status: None,
            },
            failed_profiles,
        ))
    }

    pub(crate) async fn load(&self, id: &Id) -> Result<()> {
        let result = self.load_authoritative(id).await;
        if result.as_ref().is_err_and(|error| {
            error
                .details
                .as_ref()
                .is_some_and(|details| details.reason == ErrorReason::AgentUnavailable)
        }) && self
            .state()
            .sessions
            .get(id)
            .is_some_and(|session| self.can_read_cached(session))
        {
            return Ok(());
        }
        result
    }

    pub(crate) async fn load_authoritative(&self, id: &Id) -> Result<()> {
        self.read_authoritative(id, false).await
    }

    pub(crate) async fn load_for_recovery(&self, id: &Id) -> Result<()> {
        self.read_authoritative(id, true).await
    }

    async fn read_authoritative(&self, id: &Id, recovery: bool) -> Result<()> {
        self.0.workspace.verify()?;
        let (profile, native, anchor, history_request) = {
            let mut state = self.state();
            let history_request = state.next_history_request();
            if let Some(session) = state.sessions.get_mut(id) {
                session.last_access = Instant::now();
                if recovery && !session.can_recover() {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                if !recovery && session.retains_projection() {
                    return self
                        .can_read_cached(session)
                        .then_some(())
                        .ok_or_else(|| reason(ErrorReason::SessionMissing));
                }
                (
                    session.snapshot.session.profile_id.clone(),
                    session.native.clone(),
                    Some(session.history_anchor()),
                    history_request,
                )
            } else {
                if recovery {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                let (profile, native) = state
                    .store
                    .native(id)
                    .map_err(storage_error)?
                    .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
                (profile, native, None, history_request)
            }
        };
        let agent = self.require_action(Some(&profile), Action::ReadHistory)?;
        let binding = agent.binding()?;
        if recovery && !binding.backend.released(&native, false).await {
            return Err(reason(ErrorReason::SessionBusy));
        }
        let history = binding
            .backend
            .read(&native)
            .await
            .map_err(AgentError::wire)?;
        let record = &history.session;
        if record.id != native {
            return Err(reason(ErrorReason::SessionMissing));
        }
        let mut state = self.state();
        self.0.workspace.verify()?;
        if !agent.is_current(binding.generation) {
            return Err(reason(ErrorReason::AgentUnavailable));
        }
        let observed = self.observed_history_workspace(record);
        let workspace = observed
            .as_ref()
            .filter(|workspace| self.0.workspace.contains(workspace));
        self.observe_history_scope(
            &mut state,
            id,
            history_request,
            observed.as_ref(),
            workspace,
        )?;
        if let Some(current) = state.sessions.get(id) {
            let Some(anchor) = anchor
                .as_ref()
                .filter(|_| !current.retains_projection() || (recovery && current.can_recover()))
            else {
                if recovery {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                return (workspace.is_some() && self.can_read_cached(current))
                    .then_some(())
                    .ok_or_else(|| reason(ErrorReason::SessionMissing));
            };
            if !current.matches_history_anchor(anchor) {
                return Err(reason(ErrorReason::SessionBusy));
            }
            if history_request <= current.history_observed_at {
                if recovery {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                return (workspace == current.workspace.as_ref() && self.can_read_cached(current))
                    .then_some(())
                    .ok_or_else(|| reason(ErrorReason::SessionBusy));
            }
        } else if anchor.is_some() {
            return Err(reason(ErrorReason::SessionBusy));
        }
        let Some(workspace) = workspace else {
            if let Some(current) = state.sessions.get_mut(id)
                && history_request > current.history_scope_seen_at
            {
                current.history_observed_at = history_request;
                current.history_scope_seen_at = history_request;
                if !std::mem::replace(&mut current.history_out_of_scope, true) {
                    state.publish_activity(id);
                }
            }
            return Err(reason(ErrorReason::SessionMissing));
        };
        let mut session = Session::new(
            native,
            self.summary(&agent.profile, id.clone(), record, false),
            Some(workspace.clone()),
        );
        session.history_observed_at = history_request;
        session.history_scope_seen_at = history_request;
        if let Some(current) = state.sessions.get(id) {
            session.snapshot.session.archived = current.snapshot.session.archived;
        } else {
            state.cache_slot()?;
        }
        session.workspace_changed = !state
            .store
            .bind_workspace(id, &workspace.identity())
            .map_err(storage_error)?;
        let active = state.store.active_turn(id).map_err(storage_error)?;
        let latest = history.turns.last();
        let mut matching_recovery = false;
        let allows_text_continuation = latest.is_some_and(|turn| turn.allows_text_continuation);
        let latest = latest.map(|turn| turn.identity.clone());
        populate_history(
            &state.store,
            id,
            &mut session,
            history,
            active.as_ref().map(|(public, _)| public.as_str()),
        )?;
        session.trim();
        if let Some((public_turn, native_turn)) = active {
            let matches = latest
                .as_ref()
                .is_some_and(|identity| match native_turn.as_deref() {
                    Some(bound) => identity.native_id == bound,
                    None => identity
                        .public_hint
                        .as_ref()
                        .is_some_and(|hint| hint.as_str() == public_turn),
                });
            let verified = matches
                && session.snapshot.turn.as_ref().is_some_and(|turn| {
                    turn.turn_id.as_str() == public_turn && is_terminal(turn.status)
                });
            matching_recovery = recovery && matches && allows_text_continuation && !verified;
            if (verified || matching_recovery)
                && native_turn.is_none()
                && let Some(identity) = latest.as_ref()
            {
                let public_id = Id::new(public_turn.clone())
                    .map_err(|_| public_error(ErrorCode::InternalError))?;
                state
                    .store
                    .bind_turn(id, &public_id, &identity.native_id)
                    .map_err(storage_error)?;
            }
            if verified {
                state.store.release_turn(id).map_err(storage_error)?;
            } else {
                let turn_id =
                    Id::new(public_turn).map_err(|_| public_error(ErrorCode::InternalError))?;
                let reported_model = session
                    .snapshot
                    .turn
                    .take()
                    .filter(|turn| matches && turn.turn_id == turn_id)
                    .and_then(|turn| turn.reported_model);
                session.snapshot.turn = Some(Turn {
                    turn_id,
                    status: TurnStatus::Unknown,
                    failure_code: None,
                    reported_model,
                });
            }
        }
        if let Some(current) = state.sessions.get_mut(id) {
            current.history_observed_at = history_request;
            current.history_scope_seen_at = current.history_scope_seen_at.max(history_request);
            let restored = std::mem::replace(&mut current.history_out_of_scope, false);
            let changes = current.refresh_history(session, matching_recovery);
            state.commit(id, changes, None);
            if restored {
                state.publish_activity(id);
            }
        } else {
            session.last_native_snapshot = Some(session.snapshot.clone());
            state.insert_session(id.clone(), session);
        }
        if recovery && !matching_recovery {
            return Err(reason(ErrorReason::StaleTurn));
        }
        Ok(())
    }

    pub(crate) fn can_read_cached(&self, session: &Session) -> bool {
        !session.history_out_of_scope
            && session
                .workspace
                .as_ref()
                .is_some_and(|workspace| self.0.workspace.contains(workspace))
    }

    pub(crate) fn observed_history_workspace(&self, record: &NativeSession) -> Option<Workspace> {
        Workspace::pin(record.directory.as_deref()?)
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
            configured_model: native
                .model
                .as_ref()
                .and_then(|model| reported_model(model.as_str())),
        }
    }
}

impl Session {
    pub(super) fn set_reported_model(&mut self, turn_id: &Id, model: &Id) -> Option<Change> {
        let model = reported_model(model.as_str())?;
        let turn = self.snapshot.turn.as_mut().filter(|turn| {
            &turn.turn_id == turn_id && turn.reported_model.as_ref() != Some(&model)
        })?;
        turn.reported_model = Some(model);
        Some(Change::TurnSet {
            turn: turn.clone(),
            revision: self.snapshot.revision.clone(),
        })
    }

    pub(crate) fn set_configured_model(&mut self, model: Option<Id>) -> Option<Change> {
        if self.snapshot.session.configured_model == model {
            return None;
        }
        self.snapshot.session.configured_model = model;
        Some(Change::SessionUpdated {
            session: self.snapshot.session.clone(),
            revision: self.snapshot.revision.clone(),
        })
    }

    pub(crate) fn can_recover(&self) -> bool {
        self.active.is_none()
            && !self.preparing
            && !self.loaded
            && !self.lease_releasing
            && !self.fresh
            && self.interactions.is_empty()
            && self.snapshot.interactions.is_empty()
            && self
                .snapshot
                .turn
                .as_ref()
                .is_some_and(|turn| turn.status == TurnStatus::Unknown)
    }

    fn retains_projection(&self) -> bool {
        self.active.is_some()
            || self.preparing
            || (self.fresh && self.loaded)
            || self
                .snapshot
                .turn
                .as_ref()
                .is_some_and(|turn| turn.status == TurnStatus::Unknown)
    }

    fn refresh_history(&mut self, mut native: Self, matching_recovery: bool) -> Vec<Change> {
        let mut incoming = native.snapshot.clone();
        let previous = self.last_native_snapshot.as_ref();
        let authority_changed = self.workspace != native.workspace
            || self.workspace_changed != native.workspace_changed;
        self.workspace = native.workspace.take();
        self.workspace_changed = native.workspace_changed;
        let context_changed =
            !previous.is_some_and(|previous| {
                same_turn_context(previous.turn.as_ref(), incoming.turn.as_ref())
                    && previous.timeline == incoming.timeline
            }) && !self.is_own_history_advance(previous, &incoming, matching_recovery);
        let had_previous_turn = previous.is_some_and(|view| view.turn.is_some());
        self.last_native_snapshot = Some(incoming.clone());
        self.native_history_stale |= self.loaded && (context_changed || authority_changed);
        if self.loaded && !self.native_history_stale && incoming.session.configured_model.is_none()
        {
            incoming.session.configured_model = self.snapshot.session.configured_model.clone();
        }

        let summary_changed = self.snapshot.session != incoming.session;
        let mut changes = Vec::new();
        if summary_changed || authority_changed || context_changed {
            let mut current_summary = self.snapshot.session.clone();
            current_summary
                .configured_model
                .clone_from(&incoming.session.configured_model);
            if current_summary != incoming.session || authority_changed || context_changed {
                self.generation += 1;
            }
            self.snapshot.session = incoming.session;
            if authority_changed || context_changed {
                self.snapshot.revision = new_id();
            }
            changes.push(Change::SessionUpdated {
                session: self.snapshot.session.clone(),
                revision: self.snapshot.revision.clone(),
            });
        }
        if context_changed {
            if self.snapshot.timeline != incoming.timeline {
                changes.push(Change::TimelineTrimmed {
                    item_ids: self
                        .snapshot
                        .timeline
                        .items
                        .iter()
                        .map(item_id)
                        .cloned()
                        .collect(),
                    earlier: incoming.timeline.earlier,
                });
                changes.extend(
                    incoming
                        .timeline
                        .items
                        .iter()
                        .cloned()
                        .map(|item| Change::ItemUpserted { item }),
                );
                self.adopt_timeline(&mut native);
            }
            if let Some(mut turn) = incoming.turn {
                self.history_retracted = false;
                if turn.reported_model.is_none()
                    && let Some(current) = self
                        .snapshot
                        .turn
                        .as_ref()
                        .filter(|current| current.turn_id == turn.turn_id)
                {
                    turn.reported_model.clone_from(&current.reported_model);
                }
                if self.snapshot.turn.as_ref() != Some(&turn) {
                    self.snapshot.turn = Some(turn.clone());
                    changes.push(Change::TurnSet {
                        turn,
                        revision: self.snapshot.revision.clone(),
                    });
                }
            } else if had_previous_turn {
                self.snapshot.turn = None;
                self.history_retracted = true;
                self.mark_history_reset();
            }
        } else if let Some(turn) = incoming.turn
            && let Some(model) = turn.reported_model
            && let Some(change) = self.set_reported_model(&turn.turn_id, &model)
        {
            changes.push(change);
        }
        changes
    }

    fn is_own_history_advance(
        &self,
        previous: Option<&SessionSnapshot>,
        incoming: &SessionSnapshot,
        matching_recovery: bool,
    ) -> bool {
        let Some(turn) = incoming.turn.as_ref().filter(|turn| {
            (is_terminal(turn.status) || (matching_recovery && turn.status == TurnStatus::Unknown))
                && same_turn_context(Some(turn), self.snapshot.turn.as_ref())
        }) else {
            return previous.is_none()
                && incoming.turn.is_none()
                && incoming.timeline.items.is_empty();
        };
        if same_turn_context(previous.and_then(|view| view.turn.as_ref()), Some(turn)) {
            return false;
        }
        let prefix_len = incoming
            .timeline
            .items
            .iter()
            .take_while(|item| item_turn(item) != &turn.turn_id)
            .count();
        let (prefix, persisted) = incoming.timeline.items.split_at(prefix_len);
        let mut observed = self
            .snapshot
            .timeline
            .items
            .iter()
            .filter(|item| item_turn(item) == &turn.turn_id);
        if !persisted.iter().all(|item| {
            observed
                .next()
                .is_some_and(|live| same_item_content(live, item))
        }) || observed.next().is_some()
        {
            return false;
        }
        let original = previous.map_or(&[][..], |view| view.timeline.items.as_slice());
        original == prefix
            || (incoming.timeline.earlier == Earlier::Omitted && original.ends_with(prefix))
    }
}

fn same_item_content(live: &TimelineItem, persisted: &TimelineItem) -> bool {
    let persisted_id = item_id(persisted);
    if item_id(live) == persisted_id {
        return live == persisted;
    }
    let mut live = live.clone();
    match &mut live {
        TimelineItem::User { item_id, .. }
        | TimelineItem::Assistant { item_id, .. }
        | TimelineItem::ReasoningSummary { item_id, .. }
        | TimelineItem::Plan { item_id, .. }
        | TimelineItem::Tool { item_id, .. }
        | TimelineItem::Diff { item_id, .. }
        | TimelineItem::Attachment { item_id, .. }
        | TimelineItem::Unknown { item_id, .. } => item_id.clone_from(persisted_id),
    }
    &live == persisted
}

fn item_turn(item: &TimelineItem) -> &Id {
    match item {
        TimelineItem::User { turn_id, .. }
        | TimelineItem::Assistant { turn_id, .. }
        | TimelineItem::ReasoningSummary { turn_id, .. }
        | TimelineItem::Plan { turn_id, .. }
        | TimelineItem::Tool { turn_id, .. }
        | TimelineItem::Diff { turn_id, .. }
        | TimelineItem::Attachment { turn_id, .. }
        | TimelineItem::Unknown { turn_id, .. } => turn_id,
    }
}

fn populate_history(
    store: &crate::store::Store,
    session_id: &Id,
    session: &mut Session,
    history: NativeHistory,
    active_public_turn: Option<&str>,
) -> Result<()> {
    session.snapshot.timeline.earlier = history.earlier;
    for turn in history.turns {
        let (public, observed) = history_turn(
            store,
            session_id,
            &turn.identity,
            turn.status,
            active_public_turn,
        )?;
        let status = observed.unwrap_or(turn.status);
        session.snapshot.turn = Some(Turn {
            turn_id: public.clone(),
            status,
            failure_code: failure_code(status),
            reported_model: turn
                .model
                .as_ref()
                .and_then(|model| reported_model(model.as_str())),
        });
        for item in turn.items {
            session.upsert(project_history_item(session_id, &public, item, observed));
        }
        session.trim();
    }
    Ok(())
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use crate::native::finish_release;

    #[test]
    fn history_model_evidence_does_not_invalidate_the_write_context() {
        let id = new_id();
        let turn_id = new_id();
        let make_session = |configured_model, reported_model| {
            let mut session = Session::new(
                "native".into(),
                SessionSummary {
                    session_id: id.clone(),
                    profile_id: Id::new("fixture").unwrap(),
                    agent_kind: "fixture".into(),
                    title: "Fixture".into(),
                    archived: false,
                    created_at: None,
                    updated_at: None,
                    workspace_id: None,
                    workspace_label: None,
                    configured_model,
                },
                None,
            );
            session.set_turn(Turn {
                turn_id: turn_id.clone(),
                status: TurnStatus::Completed,
                failure_code: None,
                reported_model,
            });
            session
        };
        let default_model = Id::new("native-default").unwrap();
        let history_model = Id::new("native-history").unwrap();
        let mut session = make_session(Some(default_model.clone()), None);
        session.loaded = true;
        session.last_native_snapshot = Some(session.snapshot.clone());
        let revision = session.snapshot.revision.clone();
        let anchor = session.history_anchor();
        let updates =
            session.refresh_history(make_session(None, Some(history_model.clone())), false);
        assert!(matches!(updates.as_slice(), [Change::TurnSet { .. }]));
        assert_eq!(
            session.snapshot.session.configured_model.as_ref(),
            Some(&default_model)
        );
        assert_eq!(
            session
                .snapshot
                .turn
                .as_ref()
                .unwrap()
                .reported_model
                .as_ref(),
            Some(&history_model)
        );
        assert_eq!(session.snapshot.revision, revision);
        assert_eq!(session.history_anchor(), anchor);
        assert!(!session.native_history_stale);
        assert!(
            session
                .refresh_history(make_session(None, None), false)
                .is_empty()
        );
        assert!(matches!(
            finish_release(&mut session),
            Some(Change::SessionUpdated { .. })
        ));
        assert!(session.snapshot.session.configured_model.is_none());
        assert_eq!(
            session.snapshot.turn.unwrap().reported_model,
            Some(history_model)
        );
    }
}
