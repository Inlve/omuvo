use std::collections::HashSet;

use omuvo_protocol::{
    ErrorCode, ErrorReason, Id, WorkbenchResult, WorkbenchSaveParams, WorkbenchState,
};

use crate::{
    Runtime, Workspace, public_error, reason,
    state::{Result, State},
    storage_error,
};

impl State {
    pub(crate) fn observe_workbench_scope(
        &mut self,
        workspace: &str,
        session: &Id,
        allowed: bool,
    ) -> Result<()> {
        if allowed {
            self.flush_workbench_withdrawals(workspace)?;
            if self.workbench_withdrawn_sessions.contains(session) {
                self.store
                    .restore_workbench_session(workspace, session)
                    .map_err(storage_error)?;
                self.workbench_withdrawn_sessions.remove(session);
            }
            return Ok(());
        }
        if !self.workbench_withdrawn_sessions.contains(session) {
            self.pending_workbench_withdrawals.insert(session.clone());
        }
        self.flush_workbench_withdrawals(workspace)
    }

    pub(crate) fn flush_workbench_withdrawals(&mut self, workspace: &str) -> Result<()> {
        self.pending_workbench_withdrawals.retain(|session| {
            match self.store.withdraw_workbench_session(workspace, session) {
                Ok(pruned) => {
                    if pruned {
                        self.workbench_withdrawn_sessions.insert(session.clone());
                    }
                    false
                }
                Err(_) => true,
            }
        });
        if !self.pending_workbench_withdrawals.is_empty() {
            return Err(public_error(ErrorCode::InternalError));
        }
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn observe_history_scope(
        &self,
        state: &mut State,
        session: &Id,
        request: u64,
        observed: Option<&Workspace>,
        authorized: Option<&Workspace>,
    ) -> Result<()> {
        if state.observe_scope(session, request, authorized.cloned())
            && let Some(observed) = observed
        {
            let root = &self.0.workspace;
            root.verify()?;
            if authorized.is_some() || !observed.path.starts_with(&root.path) {
                state.observe_workbench_scope(&root.identity(), session, authorized.is_some())?;
            }
        }
        Ok(())
    }

    pub(crate) fn read_workbench(&self, principal: &str) -> Result<WorkbenchResult> {
        let mut state = self.state();
        self.0.workspace.verify()?;
        let workspace = self.0.workspace.identity();
        state.flush_workbench_withdrawals(&workspace)?;
        state
            .store
            .read_workbench(principal, &workspace)
            .map_err(storage_error)
    }

    pub(crate) fn save_workbench(
        &self,
        principal: &str,
        params: WorkbenchSaveParams,
    ) -> Result<WorkbenchResult> {
        let mut state = self.state();
        let root = &self.0.workspace;
        root.verify()?;
        let workspace = root.identity();
        state.flush_workbench_withdrawals(&workspace)?;
        let previous = state
            .store
            .read_workbench(principal, &workspace)
            .map_err(storage_error)?;
        if previous.revision != params.expected_revision {
            return Err(reason(ErrorReason::StaleRevision));
        }
        if let Some(settings) = &params.state {
            if !settings.valid_shape() {
                return Err(public_error(ErrorCode::InvalidRequest));
            }
            for id in changed_references(settings, previous.state.as_ref()) {
                let scoped = if let Some(session) = state.sessions.get(id) {
                    self.can_read_cached(session)
                        && state
                            .session_scopes
                            .get(id)
                            .is_none_or(|(observed_at, workspace)| {
                                *observed_at < session.history_scope_seen_at
                                    || workspace
                                        .as_ref()
                                        .is_some_and(|workspace| root.contains(workspace))
                            })
                } else {
                    state.session_scopes.get(id).is_some_and(|(_, workspace)| {
                        workspace
                            .as_ref()
                            .is_some_and(|workspace| root.contains(workspace))
                    })
                };
                if !scoped
                    || state.workbench_withdrawn_sessions.contains(id)
                    || state.store.native(id).map_err(storage_error)?.is_none()
                {
                    return Err(reason(ErrorReason::SessionMissing));
                }
            }
        }
        root.verify()?;
        state
            .store
            .save_workbench(
                principal,
                &workspace,
                &params.expected_revision,
                params.state,
            )
            .map_err(storage_error)?
            .ok_or_else(|| reason(ErrorReason::StaleRevision))
    }
}

fn changed_references<'a>(
    state: &'a WorkbenchState,
    previous: Option<&WorkbenchState>,
) -> HashSet<&'a Id> {
    state
        .assignments
        .iter()
        .filter(|entry| previous.is_none_or(|saved| !saved.assignments.contains(entry)))
        .map(|entry| &entry.session_id)
        .chain(
            state
                .positions
                .iter()
                .filter(|entry| previous.is_none_or(|saved| !saved.positions.contains(entry)))
                .map(|entry| &entry.session_id),
        )
        .chain(
            state
                .last_session_id
                .iter()
                .filter(|id| previous.and_then(|saved| saved.last_session_id.as_ref()) != Some(id)),
        )
        .chain(
            state
                .drafts
                .iter()
                .flatten()
                .filter(|entry| {
                    previous
                        .and_then(|saved| saved.drafts.as_ref())
                        .is_none_or(|drafts| !drafts.contains(entry))
                })
                .map(|entry| &entry.session_id),
        )
        .collect()
}
