use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

use omuvo_agent_core::{
    Action, Event, InteractionHandle, InteractionResolution, InteractionResponse, NativeHistory,
    NativeItem, NativeSession, Profile, TimelineUpdate, TurnIdentity, reported_model,
};
use omuvo_protocol::{
    Change, ClosureOutcome, Earlier, ErrorCode, ErrorReason, Id, Interaction, OperationStatus,
    SessionListParams, SessionListResult, SessionSnapshot, SessionSummary, TextStatus,
    TimelineItem, Turn, TurnStatus,
};
use sha2::{Digest, Sha256};

use crate::{
    Runtime, Workspace,
    agents::{Binding, Error as AgentError},
    new_id, public_error, reason,
    state::{Page, Pending, Result, Session, item_id},
    storage_error,
};

const MAX_PAGE_SIZE: u64 = 32;
const MAX_PAGES: usize = 128;
const MAX_NATIVE_PAGES_PER_SOURCE: usize = 8;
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
        for remaining_sources in (1..=sources.len()).rev() {
            let remaining = limit as usize - sessions.len();
            if remaining == 0 {
                break;
            }
            let Some((profile, mut cursor)) = sources.pop_front() else {
                break;
            };
            let Some(agent) = self.agent(profile.as_str()) else {
                continue;
            };
            let binding = match agent.binding() {
                Ok(binding) => binding,
                Err(error) => {
                    failure = Some(AgentError::Failed(error));
                    failed_profiles.push(profile);
                    continue;
                }
            };
            let budget = remaining.div_ceil(remaining_sources);
            let original_count = sessions.len();
            let mut visited = std::collections::HashSet::new();
            for _ in 0..MAX_NATIVE_PAGES_PER_SOURCE {
                if !visited.insert(cursor.clone()) {
                    break;
                }
                let wanted = budget - (sessions.len() - original_count);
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
                for native in page.sessions.iter().take(wanted) {
                    let observed = self.observed_history_workspace(native);
                    let authorized = observed
                        .as_ref()
                        .filter(|workspace| self.0.workspace.contains(workspace));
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
                    let id = state
                        .store
                        .session(&profile, &native.id, None)
                        .map_err(storage_error)?;
                    self.observe_history_scope(
                        &mut state,
                        &id,
                        history_request,
                        Some(workspace),
                        Some(workspace),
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

    pub(crate) async fn native_event(&self, profile: &Id, event: Event, binding: Option<&Binding>) {
        match event {
            Event::Started {
                session_id,
                turn,
                user,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.confirm_start(&session, &turn, None, user, None);
                }
            }
            Event::Finished {
                session_id,
                turn,
                status,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    let release = self
                        .verify_unknown_release(profile, binding, &session_id, status)
                        .await;
                    self.complete_turn(&session, &turn, status, release);
                }
            }
            Event::FinishedWithTimeline {
                session_id,
                turn,
                status,
                updates,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.complete_turn_with_timeline(&session, &turn, status, updates);
                }
            }
            Event::Unconfirmed {
                session_id,
                turn,
                status,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    let release = self
                        .verify_unknown_release(profile, binding, &session_id, status)
                        .await;
                    self.unconfirmed_turn(&session, &turn, status, release);
                }
            }
            Event::Item {
                session_id,
                turn,
                item,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.observe_timeline(&session, &turn, TimelineUpdate::Item(item));
                }
            }
            Event::Text {
                session_id,
                turn,
                item,
                text,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.observe_timeline(&session, &turn, TimelineUpdate::Text { item, text });
                }
            }
            Event::ModelReported {
                session_id,
                turn,
                model,
            } => {
                self.observe_model(profile, &session_id, &turn, &model, binding);
            }
            Event::Released { session_id } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.observe_release(&session);
                }
            }
            Event::InteractionRequested {
                session_id,
                turn,
                handle,
                projection,
            } => {
                if !self
                    .session_id(profile, &session_id)
                    .is_some_and(|session| {
                        self.open_interaction(&session, &turn, handle.clone(), projection)
                    })
                    && let Some(binding) = binding
                {
                    let _ = binding
                        .backend
                        .respond(&handle, InteractionResponse::Reject)
                        .await;
                }
            }
            Event::InteractionResolved {
                session_id,
                handle,
                resolution,
            } => {
                if let Some(session) = self.session_id(profile, &session_id) {
                    self.resolve_interaction(&session, &handle, resolution);
                }
            }
        }
    }

    fn observe_model(
        &self,
        profile: &Id,
        native: &str,
        turn: &TurnIdentity,
        model: &Id,
        binding: Option<&Binding>,
    ) {
        let mut state = self.state();
        if let Some(binding) = binding
            && !self
                .agent(profile.as_str())
                .is_some_and(|agent| agent.is_current(binding.generation))
        {
            return;
        }
        let Some((id, session)) = state.sessions.iter_mut().find(|(_, session)| {
            session.snapshot.session.profile_id == *profile
                && session.native == native
                && self.can_read_cached(session)
        }) else {
            return;
        };
        let Some(active) = session.active.as_ref().filter(|active| {
            active.matches(turn)
                && session.snapshot.turn.as_ref().is_some_and(|current| {
                    matches!(current.status, TurnStatus::Running | TurnStatus::Stopping)
                })
        }) else {
            return;
        };
        let id = id.clone();
        let turn_id = active.id.clone();
        if let Some(change) = session.set_reported_model(&turn_id, model) {
            state.commit(&id, vec![change], None);
        }
    }

    async fn verify_unknown_release(
        &self,
        profile: &Id,
        binding: Option<&Binding>,
        native: &str,
        status: TurnStatus,
    ) -> Option<u64> {
        let binding = binding?;
        if status == TurnStatus::Unknown
            && self
                .agent(profile.as_str())
                .is_some_and(|agent| agent.supports(Action::ContinueAfterUnknown))
            && binding.backend.released(native, false).await
        {
            Some(binding.generation)
        } else {
            None
        }
    }

    fn observe_release(&self, session_id: &Id) {
        let mut state = self.state();
        if let Some(session) = state
            .sessions
            .get_mut(session_id)
            .filter(|session| session.lease_releasing)
        {
            session.retry_release_check();
        }
    }

    fn observe_timeline(&self, session_id: &Id, turn: &TurnIdentity, update: TimelineUpdate) {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        let Some(active) = session
            .active
            .as_ref()
            .filter(|active| active.matches(turn))
        else {
            return;
        };
        let turn = active.id.clone();
        if let Some(change) = project_timeline_update(session, session_id, &turn, update) {
            state.commit(session_id, vec![change], None);
        }
    }

    pub(crate) fn settle_text(
        session: &mut Session,
        turn_id: &Id,
        status: TurnStatus,
    ) -> Vec<Change> {
        let status = assistant_status(status);
        session
            .snapshot
            .timeline
            .items
            .iter_mut()
            .filter_map(|item| {
                let TimelineItem::Assistant {
                    turn_id: owner,
                    status: current,
                    ..
                } = item
                else {
                    return None;
                };
                if owner != turn_id
                    || !matches!(*current, TextStatus::Streaming | TextStatus::Unknown)
                    || *current == status
                {
                    return None;
                }
                *current = status;
                Some(Change::ItemUpserted { item: item.clone() })
            })
            .collect()
    }

    fn open_interaction(
        &self,
        session_id: &Id,
        identity: &TurnIdentity,
        native: InteractionHandle,
        mut projection: Interaction,
    ) -> bool {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(session_id) else {
            return false;
        };
        let Some(turn) = session
            .active
            .as_ref()
            .filter(|turn| turn.matches(identity))
        else {
            return false;
        };
        if session
            .snapshot
            .turn
            .as_ref()
            .is_some_and(|turn| turn.status == TurnStatus::Unknown)
        {
            return false;
        }
        if session
            .interactions
            .values()
            .any(|pending| pending.native == native)
        {
            return true;
        }
        if session.interactions.len() >= MAX_INTERACTIONS {
            return false;
        }
        let id = new_id();
        match &mut projection {
            Interaction::Approval {
                interaction_id,
                turn_id,
                ..
            }
            | Interaction::Input {
                interaction_id,
                turn_id,
                ..
            } => {
                *interaction_id = id.clone();
                *turn_id = turn.id.clone();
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
                native,
                dispatching: None,
            },
        );
        state.commit(
            session_id,
            vec![Change::InteractionOpened {
                interaction: projection,
            }],
            None,
        );
        true
    }

    fn resolve_interaction(
        &self,
        session_id: &Id,
        native: &InteractionHandle,
        resolution: InteractionResolution,
    ) {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(session_id) else {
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
            let (status, error, outcome) = match resolution {
                InteractionResolution::Responded => {
                    (OperationStatus::Succeeded, None, ClosureOutcome::Responded)
                }
                InteractionResolution::Withdrawn => (
                    OperationStatus::Failed,
                    Some(reason(ErrorReason::InteractionClosed)),
                    ClosureOutcome::Withdrawn,
                ),
                InteractionResolution::Unknown => (
                    OperationStatus::OutcomeUnknown,
                    None,
                    ClosureOutcome::Unknown,
                ),
            };
            operation.receipt.status = status;
            operation.receipt.error = error;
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
            session_id,
            vec![Change::InteractionClosed {
                interaction_id: id,
                outcome,
                operation_id,
            }],
            recipient,
        );
    }

    fn session_id(&self, profile: &Id, native: &str) -> Option<Id> {
        self.state()
            .sessions
            .iter()
            .find(|(_, session)| {
                session.snapshot.session.profile_id == *profile && session.native == native
            })
            .map(|(id, _)| id.clone())
    }

    pub(crate) fn reap_leases(&self) {
        let releases = {
            let mut state = self.state();
            let detached = state
                .sessions
                .iter()
                .filter_map(|(id, session)| {
                    (session.fresh
                        && !session.loaded
                        && !session.preparing
                        && session.active.is_none()
                        && session
                            .last_write
                            .is_some_and(|last| last.elapsed() >= LEASE_IDLE)
                        && !state.has_subscriber(id))
                    .then_some(id.clone())
                })
                .collect::<Vec<_>>();
            for id in detached {
                state.remove_session(&id);
            }
            let mut idle: Vec<_> = state
                .sessions
                .iter()
                .filter_map(|(id, session)| {
                    (session.loaded
                        && (!session.fresh || !state.has_subscriber(id))
                        && session.active.is_none()
                        && !session.lease_releasing
                        && !session.preparing
                        && !session
                            .snapshot
                            .turn
                            .as_ref()
                            .is_some_and(|turn| turn.status == TurnStatus::Unknown))
                    .then_some(
                        session
                            .last_write
                            .map(|last| (last, id.clone(), session.fresh)),
                    )
                    .flatten()
                })
                .collect();
            idle.sort_unstable_by_key(|(last, _, _)| *last);
            let mut excess = idle
                .iter()
                .filter(|(_, _, fresh)| !fresh)
                .count()
                .saturating_sub(MAX_IDLE_LEASES);
            let mut releases = idle
                .into_iter()
                .filter_map(|(last, id, fresh)| {
                    let over_budget = !fresh && excess > 0;
                    if !over_budget && last.elapsed() < LEASE_IDLE {
                        return None;
                    }
                    if over_budget {
                        excess -= 1;
                    }
                    let session = state.sessions.get_mut(&id)?;
                    let release = new_id();
                    session.lease_releasing = true;
                    session.lease_release_id = Some(release.clone());
                    session.lease_checking = true;
                    session.lease_checks = 1;
                    Some((
                        id,
                        self.agent(session.snapshot.session.profile_id.as_str())
                            .and_then(|agent| agent.binding().ok()),
                        session.native.clone(),
                        release,
                        true,
                    ))
                })
                .collect::<Vec<_>>();
            releases.extend(state.sessions.iter_mut().filter_map(|(id, session)| {
                if !session.can_check_release() {
                    return None;
                }
                let release = session.lease_release_id.clone()?;
                session.lease_checking = true;
                session.lease_checks += 1;
                Some((
                    id.clone(),
                    self.agent(session.snapshot.session.profile_id.as_str())
                        .and_then(|agent| agent.binding().ok()),
                    session.native.clone(),
                    release,
                    false,
                ))
            }));
            releases
        };
        for (id, binding, native, release, unsubscribe) in releases {
            let runtime = self.clone();
            tokio::spawn(async move {
                let Some(binding) = binding else {
                    runtime.apply_release_outcome(&id, &release, false);
                    return;
                };
                let released = binding.backend.released(&native, unsubscribe).await;
                runtime.apply_release_outcome(&id, &release, released);
            });
        }
    }

    pub(crate) fn apply_release_outcome(&self, id: &Id, release: &Id, released: bool) {
        let mut state = self.state();
        if let Some(session) = state
            .sessions
            .get_mut(id)
            .filter(|session| session.lease_release_id.as_ref() == Some(release))
        {
            if released {
                if session.fresh {
                    state.remove_session(id);
                    return;
                }
                let change = finish_release(session);
                session.last_write = Some(Instant::now());
                if let Some(change) = change {
                    state.commit(id, vec![change], None);
                }
                return;
            }
            session.lease_checking = false;
            session.last_write = Some(Instant::now());
        }
    }
}

impl Session {
    pub(crate) fn retry_release_check(&mut self) {
        if self.lease_releasing && self.lease_checks == MAX_LEASE_CHECKS {
            self.lease_checks -= 1;
        }
    }

    fn can_check_release(&self) -> bool {
        self.lease_releasing
            && !self.lease_checking
            && self.lease_checks < MAX_LEASE_CHECKS
            && self
                .last_write
                .is_none_or(|last| last.elapsed() >= LEASE_RECHECK)
    }
}

pub(crate) fn project_timeline_update(
    session: &mut Session,
    session_id: &Id,
    turn_id: &Id,
    update: TimelineUpdate,
) -> Option<Change> {
    match update {
        TimelineUpdate::Item(item) => Some(session.upsert(project_item(session_id, turn_id, item))),
        TimelineUpdate::Text { item, text } => {
            let id = derived_id(session_id, item.domain, &item.value);
            append_item_delta(session, turn_id, id, &text)
        }
        TimelineUpdate::Model(model) => session.set_reported_model(turn_id, &model),
    }
}

fn append_item_delta(session: &mut Session, turn: &Id, id: Id, delta: &str) -> Option<Change> {
    let item = session
        .snapshot
        .timeline
        .items
        .iter_mut()
        .find(|item| item_id(item) == &id)?;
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
        }
        | TimelineItem::Tool {
            turn_id,
            text: Some(text),
            truncated,
            ..
        } if turn_id == turn => (text, truncated),
        _ => return None,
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

pub(crate) fn finish_release(session: &mut Session) -> Option<Change> {
    session.loaded = false;
    session.native_history_stale = false;
    session.lease_releasing = false;
    session.lease_release_id = None;
    session.lease_checking = false;
    session.lease_checks = 0;
    session.set_configured_model(None)
}

fn assistant_status(status: TurnStatus) -> TextStatus {
    match status {
        TurnStatus::Completed => TextStatus::Completed,
        TurnStatus::Stopped => TextStatus::Cancelled,
        TurnStatus::Failed => TextStatus::Failed,
        _ => TextStatus::Unknown,
    }
}

impl Session {
    fn set_reported_model(&mut self, turn_id: &Id, model: &Id) -> Option<Change> {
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

    fn refresh_history(&mut self, native: Self, matching_recovery: bool) -> Vec<Change> {
        let mut incoming = native.snapshot;
        let previous = self.last_native_snapshot.as_ref();
        let authority_changed = self.workspace != native.workspace
            || self.workspace_changed != native.workspace_changed;
        self.workspace = native.workspace;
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
                self.snapshot.timeline = incoming.timeline;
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

fn same_turn_context(previous: Option<&Turn>, incoming: Option<&Turn>) -> bool {
    match (previous, incoming) {
        (Some(previous), Some(incoming)) => {
            previous.turn_id == incoming.turn_id
                && previous.status == incoming.status
                && previous.failure_code == incoming.failure_code
        }
        (None, None) => true,
        _ => false,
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

pub(crate) fn history_turn(
    store: &crate::store::Store,
    session_id: &Id,
    identity: &TurnIdentity,
    status: TurnStatus,
    active_public_turn: Option<&str>,
) -> Result<(Id, Option<TurnStatus>)> {
    let native = &identity.native_id;
    let public = store
        .turn_id(session_id, native)
        .map_err(storage_error)?
        .or_else(|| {
            identity
                .public_hint
                .as_ref()
                .filter(|hint| Some(hint.as_str()) == active_public_turn)
                .cloned()
        })
        .unwrap_or_else(|| derived_id(session_id, "turn", native));
    let observed = if is_terminal(status) {
        None
    } else {
        store
            .observed_turn_status(session_id, native)
            .map_err(storage_error)?
    };
    Ok((public, observed))
}

pub(crate) fn project_history_item(
    session: &Id,
    turn: &Id,
    item: NativeItem,
    observed: Option<TurnStatus>,
) -> TimelineItem {
    let mut item = project_item(session, turn, item);
    if let (Some(observed), TimelineItem::Assistant { status, .. }) = (observed, &mut item) {
        *status = assistant_status(observed);
    }
    item
}

pub(crate) fn project_item(session: &Id, turn: &Id, native: NativeItem) -> TimelineItem {
    let id = derived_id(session, native.key.domain, &native.key.value);
    let mut projection = native.projection;
    let turn_id = match &mut projection {
        TimelineItem::User { turn_id, .. }
        | TimelineItem::Assistant { turn_id, .. }
        | TimelineItem::ReasoningSummary { turn_id, .. }
        | TimelineItem::Plan { turn_id, .. }
        | TimelineItem::Tool { turn_id, .. }
        | TimelineItem::Diff { turn_id, .. }
        | TimelineItem::Attachment { turn_id, .. }
        | TimelineItem::Unknown { turn_id, .. } => turn_id,
    };
    *turn_id = turn.clone();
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
    projection
}

fn trim_text(text: &mut String, bytes: usize, truncated: &mut bool) {
    if text.len() > bytes {
        *truncated = true;
        text.truncate(text.floor_char_boundary(bytes));
    }
}

pub(crate) fn derived_id(session: &Id, domain: &str, native: &str) -> Id {
    let mut digest = Sha256::new();
    digest.update(session.as_str().as_bytes());
    digest.update(domain.as_bytes());
    digest.update(native.as_bytes());
    Id::new(format!("{:x}", digest.finalize())).expect("digest is nonempty")
}

fn cut(value: &str, bytes: usize) -> &str {
    &value[..value.floor_char_boundary(bytes.min(value.len()))]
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

#[cfg(test)]
mod model_tests {
    use super::*;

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
