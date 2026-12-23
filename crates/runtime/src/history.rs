use std::collections::{HashSet, VecDeque};

use omuvo_agent_core::Action;
use omuvo_protocol::{
    Earlier, ErrorCode, ErrorReason, MAX_HISTORY_PAGE_BYTES, MAX_HISTORY_PAGE_ITEMS,
    SessionHistoryParams, SessionHistoryResult, Timeline,
};

use crate::{
    Runtime,
    agents::Error as AgentError,
    native::{derived_id, history_turn, project_history_item},
    public_error, reason,
    state::Result,
    storage_error,
};

impl Runtime {
    pub(crate) async fn history_page(
        &self,
        params: SessionHistoryParams,
    ) -> Result<SessionHistoryResult> {
        let SessionHistoryParams {
            session_id,
            before_item_id,
        } = params;
        self.0.workspace.verify()?;
        let (profile, native, anchor, history_request) = {
            let mut state = self.state();
            let (profile, native) = state
                .store
                .native(&session_id)
                .map_err(storage_error)?
                .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
            let anchor = state
                .sessions
                .get(&session_id)
                .map(|session| {
                    self.can_read_cached(session)
                        .then(|| (session.history_anchor(), session.workspace.clone()))
                        .ok_or_else(|| reason(ErrorReason::SessionMissing))
                })
                .transpose()?;
            (profile, native, anchor, state.next_history_request())
        };
        let agent = self.require_action(Some(&profile), Action::ReadHistory)?;
        let binding = agent.binding()?;
        let _permit = self
            .0
            .history_reads
            .try_acquire()
            .map_err(|_| public_error(ErrorCode::ResourceExhausted))?;
        let history = binding
            .backend
            .read_for_paging(&native)
            .await
            .map_err(AgentError::wire)?;
        if history.session.id != native {
            return Err(reason(ErrorReason::SessionMissing));
        }
        let mut page = VecDeque::new();
        let mut projected_bytes = 2;
        let mut earlier = history.earlier;
        let mut seen = HashSet::new();
        let mut found = false;
        let mut candidates = Vec::new();
        let mut duplicate = false;
        for turn in history.turns.into_iter().rev() {
            for item in turn.items.into_iter().rev() {
                let id = derived_id(&session_id, item.key.domain, &item.key.value);
                if !seen.insert(id.clone()) {
                    duplicate = true;
                }
                if id == before_item_id {
                    found = true;
                } else if found && candidates.len() <= MAX_HISTORY_PAGE_ITEMS {
                    candidates.push((turn.identity.clone(), turn.status, item));
                }
            }
        }
        let mut state = self.state();
        self.0.workspace.verify()?;
        if !agent.is_current(binding.generation) {
            return Err(reason(ErrorReason::AgentUnavailable));
        }
        let observed = self.observed_history_workspace(&history.session);
        let workspace = observed
            .as_ref()
            .filter(|workspace| self.0.workspace.contains(workspace));
        self.observe_history_scope(
            &mut state,
            &session_id,
            history_request,
            observed.as_ref(),
            workspace,
        )?;
        let workspace = workspace.ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        let current = state.sessions.get(&session_id);
        if current.is_some_and(|session| {
            !self.can_read_cached(session)
                || session.native != native
                || session.snapshot.session.profile_id != profile
        }) {
            return Err(reason(ErrorReason::SessionMissing));
        }
        let changed = match (current, anchor) {
            (Some(current), Some((anchor, original_workspace))) => {
                !current.matches_history_anchor(&anchor)
                    || current.workspace != original_workspace
                    || current.workspace.as_ref() != Some(workspace)
            }
            (None, Some(_)) => true,
            (Some(current), None) => current.workspace.as_ref() != Some(workspace),
            (None, None) => false,
        };
        if changed || !found || duplicate {
            return Err(reason(ErrorReason::StaleRevision));
        }

        let active = state
            .store
            .active_turn(&session_id)
            .map_err(storage_error)?;
        for (identity, status, native_item) in candidates {
            if page.len() == MAX_HISTORY_PAGE_ITEMS {
                earlier = Earlier::Omitted;
                break;
            }
            let (turn, observed) = history_turn(
                &state.store,
                &session_id,
                &identity,
                status,
                active.as_ref().map(|(public, _)| public.as_str()),
            )?;
            let item = project_history_item(&session_id, &turn, native_item, observed);
            projected_bytes += serde_json::to_vec(&item)
                .map_err(|_| public_error(ErrorCode::InternalError))?
                .len()
                + usize::from(!page.is_empty());
            if projected_bytes > MAX_HISTORY_PAGE_BYTES {
                if page.is_empty() {
                    return Err(public_error(ErrorCode::ResourceExhausted));
                }
                earlier = Earlier::Omitted;
                break;
            }
            page.push_front(item);
        }
        Ok(SessionHistoryResult {
            session_id,
            before_item_id,
            timeline: Timeline {
                items: page.into(),
                earlier,
            },
        })
    }
}
