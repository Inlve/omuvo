use std::time::Instant;

use omuvo_agent_core::{StartOutcome, TurnInput, reported_model};
use omuvo_protocol::{ErrorCode, ErrorReason, Id, OperationStatus, TurnStatus};

use super::{finish, mark_dispatch};
use crate::{
    Runtime, Workspace,
    agents::{Binding, Error as AgentError},
    native::is_terminal,
    public_error, reason,
    state::{Operation, Result, Session},
};

enum Preparation {
    Reused,
    Resumed { model: Option<Id> },
}

impl Runtime {
    pub(super) async fn create_native(
        &self,
        profile: Id,
        binding: Binding,
        session_id: Id,
        mut operation: Operation,
    ) {
        let agent = self.agent(profile.as_str()).expect("accepted Agent exists");
        {
            let mut state = self.state();
            let verified = if agent.is_current(binding.generation) {
                self.0.workspace.verify()
            } else {
                Err(reason(ErrorReason::AgentUnavailable))
            };
            if let Err(error) = verified {
                finish(&state, &mut operation, OperationStatus::Failed, Some(error));
                state.creating -= 1;
                return;
            }
            if !mark_dispatch(&state, &mut operation) {
                state.creating -= 1;
                return;
            }
        }
        let result = binding.backend.create(&self.0.workspace.path).await;
        let mut state = self.state();
        state.creating -= 1;
        if !agent.is_current(binding.generation) {
            finish(
                &state,
                &mut operation,
                OperationStatus::OutcomeUnknown,
                None,
            );
            return;
        }
        match result {
            Ok(Some(native)) => {
                let workspace = native
                    .directory
                    .as_deref()
                    .and_then(|path| self.bind_workspace(path));
                if workspace.as_ref() != Some(&self.0.workspace)
                    || state
                        .store
                        .session(&profile, &native.id, Some(&session_id))
                        .ok()
                        .as_ref()
                        != Some(&session_id)
                    || !state
                        .store
                        .bind_workspace(&session_id, &self.0.workspace.identity())
                        .unwrap_or(false)
                {
                    finish(
                        &state,
                        &mut operation,
                        OperationStatus::OutcomeUnknown,
                        None,
                    );
                    return;
                }
                let mut session = Session::new(
                    native.id.clone(),
                    self.summary(&agent.profile, session_id.clone(), &native, false),
                    workspace,
                );
                session.loaded = true;
                session.fresh = true;
                session.last_write = Some(Instant::now());
                state.insert_session(session_id, session);
                finish(&state, &mut operation, OperationStatus::Succeeded, None);
            }
            Ok(None) | Err(AgentError::OutcomeUnknown) => finish(
                &state,
                &mut operation,
                OperationStatus::OutcomeUnknown,
                None,
            ),
            Err(AgentError::Failed(error)) => {
                finish(&state, &mut operation, OperationStatus::Failed, Some(error))
            }
        }
    }

    pub(super) async fn start_native(
        &self,
        session_id: Id,
        turn_id: Id,
        input: TurnInput,
        inspected_generation: Option<u64>,
    ) {
        let (native, workspace, loaded, stale, generation, binding, profile_id, recovery) = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&session_id).filter(|session| {
                session
                    .active
                    .as_ref()
                    .is_some_and(|turn| turn.id == turn_id)
            }) else {
                return;
            };
            let Some(workspace) = session.workspace.clone() else {
                return;
            };
            let profile = &session.snapshot.session.profile_id;
            let binding = match self
                .require_action(Some(profile), input.action())
                .and_then(|agent| agent.binding())
                .and_then(|binding| {
                    if inspected_generation
                        .is_none_or(|generation| generation == binding.generation)
                    {
                        Ok(binding)
                    } else {
                        Err(reason(ErrorReason::AgentCapabilityUnavailable))
                    }
                }) {
                Ok(binding) => binding,
                Err(error) => {
                    self.close_turn(&mut state, &session_id, TurnStatus::Failed, Some(error));
                    return;
                }
            };
            session.preparing = true;
            (
                session.native.clone(),
                workspace,
                session.loaded,
                session.native_history_stale,
                session.generation,
                binding,
                profile.clone(),
                session
                    .active
                    .as_ref()
                    .is_some_and(|turn| turn.supersedes.is_some()),
            )
        };
        let options = binding
            .backend
            .validate_turn_options(&input)
            .await
            .map_err(AgentError::wire);
        let preparation = match options {
            Ok(()) if recovery && !binding.backend.released(&native, false).await => {
                Err(reason(ErrorReason::SessionBusy))
            }
            Ok(())
                if self
                    .agent(profile_id.as_str())
                    .is_some_and(|agent| agent.is_current(binding.generation)) =>
            {
                self.prepare(&native, &workspace, &binding, loaded, stale)
                    .await
            }
            Ok(()) => Err(reason(ErrorReason::AgentUnavailable)),
            Err(error) => Err(error),
        };
        {
            let mut state = self.state();
            let Some(session) = state
                .sessions
                .get_mut(&session_id)
                .filter(|session| session.generation == generation)
            else {
                return;
            };
            session.preparing = false;
            if preparation.is_ok() {
                session.loaded = true;
                session.native_history_stale = false;
                session.last_write = Some(Instant::now());
            }
            let Some(active) = session.active.as_mut() else {
                return;
            };
            let preparation = match preparation {
                Ok(preparation) => preparation,
                Err(error) => {
                    self.close_turn(&mut state, &session_id, TurnStatus::Failed, Some(error));
                    return;
                }
            };
            if !self
                .agent(profile_id.as_str())
                .is_some_and(|agent| agent.is_current(binding.generation))
            {
                self.close_turn(
                    &mut state,
                    &session_id,
                    TurnStatus::Failed,
                    Some(reason(ErrorReason::AgentUnavailable)),
                );
                return;
            }
            let mut start = active.start.clone();
            let supersedes = active.supersedes.clone();
            let marked = if let Some(previous) = supersedes.as_ref() {
                start.receipt.status = OperationStatus::InProgress;
                state
                    .store
                    .dispatch_recovery(
                        &session_id,
                        previous,
                        &turn_id,
                        &start.principal,
                        &start.receipt,
                    )
                    .is_ok()
            } else {
                mark_dispatch(&state, &mut start)
            };
            if !marked {
                self.close_turn(
                    &mut state,
                    &session_id,
                    TurnStatus::Failed,
                    Some(public_error(ErrorCode::InternalError)),
                );
                return;
            }
            let Some(active) = state
                .sessions
                .get_mut(&session_id)
                .and_then(|session| session.active.as_mut())
            else {
                return;
            };
            active.dispatched = true;
            active.start = start;
            let configuration = match preparation {
                _ if input.model.is_some() => Some(None),
                Preparation::Resumed { model } => Some(model),
                Preparation::Reused => None,
            };
            if let Some(model) = configuration
                && let Some(session) = state.sessions.get_mut(&session_id)
                && let Some(change) = session.set_configured_model(model)
            {
                state.commit(&session_id, vec![change], None);
            }
        }

        let result = binding
            .backend
            .start_turn(&native, &turn_id, &input, &workspace.path)
            .await;
        match result {
            Ok(StartOutcome::Reported) => {}
            Ok(StartOutcome::Dispatched { turn, .. }) => {
                if turn.public_hint.as_ref() != Some(&turn_id) {
                    self.start_dispatch_unknown(&session_id, &turn_id);
                    return;
                }
                let mut state = self.state();
                if let Some(active) = state
                    .sessions
                    .get_mut(&session_id)
                    .and_then(|session| session.active.as_mut())
                    .filter(|active| active.id == turn_id && active.native.is_none())
                {
                    active.interrupt_target = Some(turn.native_id);
                    self.schedule_stop(&mut state, &session_id);
                }
            }
            Ok(StartOutcome::Confirmed { turn, status }) => {
                if !self.confirm_start(
                    &session_id,
                    &turn,
                    Some(&turn_id),
                    None,
                    status
                        .filter(|status| is_terminal(*status))
                        .map(|status| (status, Vec::new())),
                ) {
                    self.start_dispatch_unknown(&session_id, &turn_id);
                }
            }
            Err(AgentError::OutcomeUnknown) => self.start_dispatch_unknown(&session_id, &turn_id),
            Err(AgentError::Failed(error)) => {
                let mut state = self.state();
                if state
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.active.as_ref())
                    .is_some_and(|turn| turn.id == turn_id && turn.native.is_none())
                {
                    self.close_turn(&mut state, &session_id, TurnStatus::Failed, Some(error));
                }
            }
        }
    }

    async fn prepare(
        &self,
        native: &str,
        workspace: &Workspace,
        binding: &Binding,
        loaded: bool,
        stale: bool,
    ) -> Result<Preparation> {
        workspace.verify()?;
        self.0.workspace.verify()?;
        if loaded && !stale {
            return Ok(Preparation::Reused);
        }
        if loaded && !binding.backend.released(native, true).await {
            return Err(reason(ErrorReason::SessionBusy));
        }
        let record = binding
            .backend
            .resume(native, &workspace.path)
            .await
            .map_err(AgentError::wire)?
            .filter(|record| record.id == native)
            .ok_or_else(|| reason(ErrorReason::WorkspaceChanged))?;
        if record
            .directory
            .as_deref()
            .and_then(|cwd| self.bind_workspace(cwd))
            .as_ref()
            != Some(workspace)
        {
            return Err(reason(ErrorReason::WorkspaceChanged));
        }
        workspace.verify()?;
        Ok(Preparation::Resumed {
            model: record
                .model
                .as_ref()
                .and_then(|model| reported_model(model.as_str())),
        })
    }
}
