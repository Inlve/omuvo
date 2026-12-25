use std::time::Instant;

use omuvo_agent_core::{NativeItem, TimelineUpdate, TurnIdentity};
use omuvo_protocol::{
    Change, ClosureOutcome, ErrorReason, Id, OperationStatus, Turn, TurnStatus, WireError,
};

use super::{CONFIRM_TIMEOUT, finish, mark_dispatch, terminal_operation};
use crate::{
    Runtime,
    agents::Error as AgentError,
    native::{failure_code, finish_release, is_terminal, project_item, project_timeline_update},
    reason,
    state::{Operation, State},
};

impl Runtime {
    pub(crate) fn confirm_start(
        &self,
        session_id: &Id,
        turn: &TurnIdentity,
        expected: Option<&Id>,
        user: Option<NativeItem>,
        terminal: Option<(TurnStatus, Vec<TimelineUpdate>)>,
    ) -> bool {
        let mut state = self.state();
        let Some(active) = state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
        else {
            return false;
        };
        if !active.dispatched
            || expected.is_some_and(|id| id != &active.id)
            || turn.public_hint.as_ref().is_some_and(|id| id != &active.id)
        {
            return false;
        }
        let native = turn.native_id.as_str();
        if let Some(bound) = active.native.as_deref() {
            if bound != native {
                return false;
            }
            if let Some((status, updates)) = terminal {
                self.finish_confirmed_turn(&mut state, session_id, status, updates);
            }
            return true;
        }
        if active
            .interrupt_target
            .as_deref()
            .is_some_and(|target| target != native)
        {
            return false;
        }
        if state
            .store
            .bind_turn(session_id, &active.id, native)
            .is_err()
        {
            if turn.public_hint.is_some()
                && state.sessions[session_id]
                    .snapshot
                    .turn
                    .as_ref()
                    .is_some_and(|current| current.status != TurnStatus::Unknown)
            {
                self.close_turn(&mut state, session_id, TurnStatus::Unknown, None);
            }
            return false;
        }
        let mut start = active.start.clone();
        finish(&state, &mut start, OperationStatus::Succeeded, None);
        let session = state
            .sessions
            .get_mut(session_id)
            .expect("active session exists");
        session.fresh = false;
        let active = session.active.as_mut().expect("active turn exists");
        active.native = Some(native.into());
        active.start = start;
        if let Some((status, updates)) = terminal {
            self.finish_confirmed_turn(&mut state, session_id, status, updates);
            return true;
        }
        let status = if active.stop.is_some() {
            TurnStatus::Stopping
        } else {
            TurnStatus::Running
        };
        let id = active.id.clone();
        let user = user.map(|item| project_item(session_id, &id, item));
        let changed = session.set_turn(Turn {
            turn_id: id,
            status,
            failure_code: None,
            reported_model: None,
        });
        let mut changes = vec![changed];
        if let Some(user) = user {
            changes.push(session.upsert(user));
        }
        state.commit(session_id, changes, None);
        self.schedule_stop(&mut state, session_id);
        true
    }

    pub(crate) fn complete_turn(
        &self,
        session_id: &Id,
        turn: &TurnIdentity,
        status: TurnStatus,
        released_generation: Option<u64>,
    ) {
        if turn.public_hint.is_some() && is_terminal(status) {
            self.complete_turn_with_timeline(session_id, turn, status, Vec::new());
            return;
        }
        let mut state = self.state();
        if state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
            .is_some_and(|active| active.matches(turn))
        {
            self.close_turn(
                &mut state,
                session_id,
                if is_terminal(status) {
                    status
                } else {
                    TurnStatus::Unknown
                },
                None,
            );
            self.detach_released_unknown(&mut state, session_id, released_generation);
        }
    }

    pub(crate) fn complete_turn_with_timeline(
        &self,
        session_id: &Id,
        turn: &TurnIdentity,
        status: TurnStatus,
        updates: Vec<TimelineUpdate>,
    ) {
        if turn.public_hint.is_some() && is_terminal(status) {
            self.confirm_start(session_id, turn, None, None, Some((status, updates)));
        }
    }

    fn finish_confirmed_turn(
        &self,
        state: &mut State,
        session_id: &Id,
        status: TurnStatus,
        updates: Vec<TimelineUpdate>,
    ) {
        let Some(turn_id) = state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
            .map(|active| active.id.clone())
        else {
            return;
        };
        for update in updates {
            let session = state
                .sessions
                .get_mut(session_id)
                .expect("confirmed session exists");
            if let Some(change) = project_timeline_update(session, session_id, &turn_id, update) {
                state.commit(session_id, vec![change], None);
            }
        }
        self.close_turn(state, session_id, status, None);
    }

    pub(crate) fn retire_native(&self, profile: &Id, generation: u64) {
        let mut state = self.state();
        if self
            .agent(profile.as_str())
            .is_some_and(|agent| agent.retire(generation))
        {
            self.native_disconnected(&mut state, profile);
        }
    }

    pub(crate) fn native_disconnected(&self, state: &mut State, profile: &Id) {
        let affected = state
            .sessions
            .iter()
            .filter(|(_, session)| &session.snapshot.session.profile_id == profile)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in affected {
            let session = state
                .sessions
                .get_mut(&id)
                .expect("affected session exists");
            let change = finish_release(session);
            session.preparing = false;
            session.generation += 1;
            let mut unsent = Vec::new();
            for interaction in session.interactions.values_mut() {
                if let Some(operation) = take_accepted(&mut interaction.dispatching) {
                    unsent.push(operation);
                }
            }
            let dispatched = session.active.as_mut().map(|turn| {
                if let Some(stop) = take_accepted(&mut turn.stop) {
                    unsent.push(stop);
                }
                turn.dispatched
            });
            if let Some(change) = change {
                state.commit(&id, vec![change], None);
            }
            for mut operation in unsent {
                finish(
                    state,
                    &mut operation,
                    OperationStatus::Failed,
                    Some(reason(ErrorReason::AgentUnavailable)),
                );
            }
            if let Some(dispatched) = dispatched {
                let (status, error) = if dispatched {
                    (TurnStatus::Unknown, None)
                } else {
                    (
                        TurnStatus::Failed,
                        Some(reason(ErrorReason::AgentUnavailable)),
                    )
                };
                self.close_turn(state, &id, status, error);
                let session = state
                    .sessions
                    .get_mut(&id)
                    .expect("affected session exists");
                session.active = None;
                if dispatched {
                    session.fresh = false;
                }
            }
        }
    }

    pub(crate) fn unconfirmed_turn(
        &self,
        session_id: &Id,
        turn: &TurnIdentity,
        status: TurnStatus,
        released_generation: Option<u64>,
    ) {
        let mut state = self.state();
        if !state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
            .is_some_and(|active| {
                turn.public_hint.as_ref() == Some(&active.id)
                    && active.dispatched
                    && active.native.is_none()
                    && active
                        .interrupt_target
                        .as_deref()
                        .is_none_or(|target| target == turn.native_id)
            })
        {
            return;
        }
        let status = if is_terminal(status) {
            status
        } else {
            TurnStatus::Unknown
        };
        let error = match status {
            TurnStatus::Stopped => Some(reason(ErrorReason::StaleTurn)),
            TurnStatus::Failed => Some(reason(ErrorReason::AgentUnavailable)),
            _ => None,
        };
        self.close_turn(&mut state, session_id, status, error);
        self.detach_released_unknown(&mut state, session_id, released_generation);
    }

    fn detach_released_unknown(
        &self,
        state: &mut State,
        session_id: &Id,
        released_generation: Option<u64>,
    ) {
        let Some(generation) = released_generation else {
            return;
        };
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        if !self
            .agent(session.snapshot.session.profile_id.as_str())
            .is_some_and(|agent| agent.is_current(generation))
            || !session.snapshot.turn.as_ref().is_some_and(|turn| {
                turn.status == TurnStatus::Unknown
                    && session
                        .active
                        .as_ref()
                        .is_some_and(|active| active.dispatched && active.id == turn.turn_id)
            })
        {
            return;
        }
        let unsent_stop = session
            .active
            .take()
            .and_then(|mut turn| take_accepted(&mut turn.stop));
        let change = finish_release(session);
        session.fresh = false;
        if let Some(change) = change {
            state.commit(session_id, vec![change], None);
        }
        if let Some(mut operation) = unsent_stop {
            finish(
                state,
                &mut operation,
                OperationStatus::Failed,
                Some(reason(ErrorReason::AgentUnavailable)),
            );
        }
    }

    pub(super) fn start_dispatch_unknown(&self, session_id: &Id, expected: &Id) {
        let mut state = self.state();
        if state
            .sessions
            .get(session_id)
            .filter(|session| {
                session
                    .snapshot
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.status != TurnStatus::Unknown)
            })
            .and_then(|session| session.active.as_ref())
            .is_some_and(|active| &active.id == expected && active.native.is_none())
        {
            self.close_turn(&mut state, session_id, TurnStatus::Unknown, None);
        }
    }

    pub(super) fn close_turn(
        &self,
        state: &mut State,
        session_id: &Id,
        status: TurnStatus,
        start_error: Option<WireError>,
    ) {
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        let Some(mut turn) = session.active.take() else {
            return;
        };
        let restored = turn.supersedes.as_ref().filter(|_| !turn.dispatched);
        let status = if status == TurnStatus::Unknown || restored.is_some() {
            status
        } else {
            let finalized = match turn.native.as_deref() {
                Some(native) => state
                    .store
                    .finalize_observed_turn(session_id, &turn.id, native, status),
                None => state.store.release_turn(session_id),
            };
            if finalized.is_ok() {
                status
            } else {
                TurnStatus::Unknown
            }
        };
        let mut changes = vec![
            session.set_turn(Turn {
                turn_id: restored.unwrap_or(&turn.id).clone(),
                status: if restored.is_some() {
                    TurnStatus::Unknown
                } else {
                    status
                },
                failure_code: restored.is_none().then(|| failure_code(status)).flatten(),
                reported_model: restored
                    .and_then(|id| {
                        session
                            .last_native_snapshot
                            .as_ref()?
                            .turn
                            .as_ref()
                            .filter(|turn| &turn.turn_id == id)
                    })
                    .and_then(|turn| turn.reported_model.clone()),
            }),
        ];
        if restored.is_some() {
            session.loaded = false;
        }
        changes.extend(Self::settle_text(session, &turn.id, status));
        let pending = std::mem::take(&mut session.interactions);
        session.snapshot.interactions.clear();
        session.last_write = Some(Instant::now());
        if let Some(error) = start_error {
            finish(state, &mut turn.start, OperationStatus::Failed, Some(error));
        } else if !terminal_operation(turn.start.receipt.status) {
            finish(
                state,
                &mut turn.start,
                OperationStatus::OutcomeUnknown,
                None,
            );
        }
        if let Some(stop) = turn.stop.as_mut() {
            match status {
                TurnStatus::Stopped => finish(state, stop, OperationStatus::Succeeded, None),
                TurnStatus::Completed | TurnStatus::Failed => finish(
                    state,
                    stop,
                    OperationStatus::Failed,
                    Some(reason(ErrorReason::TurnAlreadyCompleted)),
                ),
                TurnStatus::Unknown
                    if stop.receipt.status == OperationStatus::Accepted
                        && turn.native.is_none() => {}
                _ => finish(state, stop, OperationStatus::OutcomeUnknown, None),
            }
        }
        for (id, interaction) in pending {
            if let Some(mut receipt) = interaction.dispatching {
                finish(state, &mut receipt, OperationStatus::OutcomeUnknown, None);
            }
            changes.push(Change::InteractionClosed {
                interaction_id: id,
                outcome: ClosureOutcome::Withdrawn,
                operation_id: None,
            });
        }
        if status == TurnStatus::Unknown
            && let Some(session) = state.sessions.get_mut(session_id)
        {
            session.active = Some(turn);
        }
        state.commit(session_id, changes, None);
    }

    pub(super) fn schedule_stop(&self, state: &mut State, session_id: &Id) {
        let Some(session) = state.sessions.get(session_id) else {
            return;
        };
        let Some(active) = session.active.as_ref() else {
            return;
        };
        let native_turn = active
            .native
            .clone()
            .or_else(|| active.interrupt_target.clone());
        let Some(native_turn) = native_turn else {
            return;
        };
        let Some(stop) = active
            .stop
            .clone()
            .filter(|stop| stop.receipt.status == OperationStatus::Accepted)
        else {
            return;
        };
        let native_session = session.native.clone();
        let profile_id = session.snapshot.session.profile_id.clone();
        let Some(binding) = self
            .agent(profile_id.as_str())
            .and_then(|agent| agent.binding().ok())
        else {
            return;
        };
        let runtime = self.clone();
        let session_id = session_id.clone();
        tokio::spawn(async move {
            let mut stop = stop;
            {
                let mut state = runtime.state();
                let relevant = state
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.active.as_ref())
                    .and_then(|active| active.stop.as_ref())
                    .is_some_and(|pending| {
                        pending.same_dispatch(&stop)
                            && pending.receipt.status == OperationStatus::Accepted
                    });
                if !relevant || !mark_dispatch(&state, &mut stop) {
                    return;
                }
                let active = state
                    .sessions
                    .get_mut(&session_id)
                    .and_then(|session| session.active.as_mut())
                    .expect("stop still owns turn");
                active.stop = Some(stop.clone());
            }
            let result = binding
                .backend
                .interrupt(&native_session, &native_turn)
                .await;
            match result {
                Ok(_) => {
                    let core = std::sync::Arc::downgrade(&runtime.0);
                    tokio::spawn(async move {
                        tokio::time::sleep(CONFIRM_TIMEOUT).await;
                        if let Some(core) = core.upgrade() {
                            Runtime(core).pending_stop_unknown(&session_id, &stop);
                        }
                    });
                }
                Err(AgentError::OutcomeUnknown) => runtime.pending_stop_unknown(&session_id, &stop),
                Err(AgentError::Failed(error)) => {
                    runtime.interrupt_failed(&session_id, &stop, error);
                }
            }
        });
    }

    fn interrupt_failed(&self, session_id: &Id, operation: &Operation, error: WireError) {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        let Some(active) = session.active.as_mut() else {
            return;
        };
        if !active
            .stop
            .as_ref()
            .is_some_and(|stop| stop.same_dispatch(operation))
        {
            return;
        }
        active.stop = None;
        let turn_id = active.id.clone();
        let status = match session.snapshot.turn.as_ref().map(|turn| turn.status) {
            Some(TurnStatus::Unknown) => TurnStatus::Unknown,
            _ if active.native.is_some() => TurnStatus::Running,
            _ => TurnStatus::Starting,
        };
        let changed = session.set_turn(Turn {
            turn_id,
            status,
            failure_code: None,
            reported_model: None,
        });
        finish(
            &state,
            &mut operation.clone(),
            OperationStatus::Failed,
            Some(error),
        );
        state.commit(session_id, vec![changed], None);
    }

    fn pending_stop_unknown(&self, session_id: &Id, operation: &Operation) {
        let mut state = self.state();
        let Some(active) = state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
        else {
            return;
        };
        if active
            .stop
            .as_ref()
            .is_some_and(|stop| stop.same_dispatch(operation))
        {
            let mut current = operation.clone();
            finish(&state, &mut current, OperationStatus::OutcomeUnknown, None);
            if let Some(active) = state
                .sessions
                .get_mut(session_id)
                .and_then(|session| session.active.as_mut())
            {
                active.stop = Some(current);
            }
        }
    }
}

fn take_accepted(operation: &mut Option<Operation>) -> Option<Operation> {
    if operation
        .as_ref()
        .is_some_and(|operation| operation.receipt.status == OperationStatus::Accepted)
    {
        operation.take()
    } else {
        None
    }
}
