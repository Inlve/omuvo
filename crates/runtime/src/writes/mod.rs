mod dispatch;
pub(crate) mod interactions;
mod turns;

use std::time::Duration;

use omuvo_agent_core::{
    Action, InteractionHandle, InteractionResponse as NativeResponse, TurnInput,
};
use omuvo_protocol::{
    ErrorCode, ErrorReason, Id, MAX_PROMPT_BYTES, Method, OperationDetails, OperationReceipt,
    OperationStatus, Request, Turn, TurnContinueAfterUnknownParams, TurnStatus, WireError,
};

use self::interactions::check_response;
use crate::{
    ConnectionID, Runtime,
    agents::Binding,
    native::is_terminal,
    new_id,
    prompt::validate_png,
    public_error, reason,
    state::{ActiveTurn, Operation, Result, State},
    storage_error,
    store::intent,
};

const MAX_FRESH_SESSIONS: usize = 16;
pub(super) const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

enum Dispatch {
    Create(Id, Binding),
    Start(TurnInput, Option<u64>, Option<Id>),
    Stop,
    Interaction(Binding, InteractionHandle, NativeResponse),
}

impl Runtime {
    pub(crate) async fn write(
        &self,
        peer: &ConnectionID,
        principal: &str,
        request: Request,
    ) -> Result<OperationReceipt> {
        let operation_id = match &request {
            Request::SessionCreate { operation_id, .. }
            | Request::TurnStart { operation_id, .. }
            | Request::TurnContinueAfterUnknown { operation_id, .. }
            | Request::TurnStartImage { operation_id, .. }
            | Request::TurnStop { operation_id, .. }
            | Request::InteractionRespond { operation_id, .. } => operation_id.clone(),
            _ => return Err(public_error(ErrorCode::UnsupportedMethod)),
        };
        let mut payload =
            serde_json::to_value(&request).map_err(|_| public_error(ErrorCode::InternalError))?;
        if let Some(object) = payload.as_object_mut() {
            object.remove("requestId");
            object.remove("operationId");
        }
        let signature = intent(&payload);
        {
            let state = self.state();
            if let Some(receipt) = existing(&state, principal, &operation_id, &signature)? {
                return Ok(receipt);
            }
        }
        let mut recovery_load = Ok(None);
        match &request {
            Request::TurnStart { params, .. } => {
                self.load_authoritative(&params.session_id).await?;
            }
            Request::TurnContinueAfterUnknown { params, .. } => {
                let generation = {
                    let state = self.state();
                    self.validate_recovery(&state, params)?
                };
                recovery_load = self
                    .load_for_recovery(&params.session_id)
                    .await
                    .map(|()| Some(generation));
            }
            Request::TurnStartImage { params, .. } => {
                validate_png(&params.png_base64)?;
                self.load_authoritative(&params.session_id).await?;
            }
            _ => {}
        }

        let mut state = self.state();
        if !state.peers.contains_key(peer) {
            return Err(public_error(ErrorCode::Unauthenticated));
        }
        if let Some(receipt) = existing(&state, principal, &operation_id, &signature)? {
            return Ok(receipt);
        }
        let recovery_generation = recovery_load?;

        let (details, dispatch) = match request {
            Request::SessionCreate { params, .. } => {
                let agent =
                    self.require_action(params.profile_id.as_ref(), Action::CreateSession)?;
                let fresh = state
                    .sessions
                    .values()
                    .filter(|session| session.fresh)
                    .count();
                if fresh + state.creating >= MAX_FRESH_SESSIONS {
                    return Err(public_error(ErrorCode::ResourceExhausted));
                }
                if params
                    .workspace_id
                    .as_ref()
                    .is_some_and(|id| id.as_str() != "local")
                {
                    return Err(reason(ErrorReason::WorkspaceMissing));
                }
                self.0.workspace.verify()?;
                state.cache_slot()?;
                (
                    details(new_id(), None, None),
                    Dispatch::Create(agent.profile.id.clone(), agent.binding()?),
                )
            }
            Request::TurnStart { params, .. } => self.validate_start(
                &mut state,
                peer,
                params.session_id,
                &params.expected_revision,
                TurnInput {
                    text: params.text.as_str().into(),
                    png_base64: None,
                    model: params.model,
                    effort: params.effort,
                },
                None,
            )?,
            Request::TurnContinueAfterUnknown { params, .. } => {
                if Some(self.validate_recovery(&state, &params)?) != recovery_generation {
                    return Err(reason(ErrorReason::AgentUnavailable));
                }
                self.validate_start(
                    &mut state,
                    peer,
                    params.session_id,
                    &params.expected_revision,
                    TurnInput {
                        text: params.text.as_str().into(),
                        png_base64: None,
                        model: None,
                        effort: None,
                    },
                    Some(params.previous_turn_id),
                )?
            }
            Request::TurnStartImage { params, .. } => self.validate_start(
                &mut state,
                peer,
                params.session_id,
                &params.expected_revision,
                TurnInput {
                    text: params.text.as_str().into(),
                    png_base64: Some(params.png_base64),
                    model: params.model,
                    effort: params.effort,
                },
                None,
            )?,
            Request::TurnStop { params, .. } => {
                let session = state
                    .sessions
                    .get(&params.session_id)
                    .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
                self.require_action(Some(&session.snapshot.session.profile_id), Action::StopTurn)?;
                let active = session
                    .active
                    .as_ref()
                    .filter(|turn| turn.id == params.turn_id)
                    .ok_or_else(|| reason(ErrorReason::StaleTurn))?;
                if session
                    .snapshot
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.status == TurnStatus::Unknown)
                {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                if active.stop.is_some() {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                (
                    details(params.session_id, Some(params.turn_id), None),
                    Dispatch::Stop,
                )
            }
            Request::InteractionRespond { params, .. } => {
                let session = state
                    .sessions
                    .get(&params.session_id)
                    .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
                let agent = self
                    .require_action(Some(&session.snapshot.session.profile_id), Action::Respond)?;
                let pending = session
                    .interactions
                    .get(&params.interaction_id)
                    .filter(|pending| pending.dispatching.is_none())
                    .ok_or_else(|| reason(ErrorReason::InteractionClosed))?;
                if !session
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == params.turn_id)
                {
                    return Err(reason(ErrorReason::StaleTurn));
                }
                if session
                    .snapshot
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.status == TurnStatus::Unknown)
                {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                let response = check_response(&pending.projection, params.response)?;
                (
                    details(
                        params.session_id,
                        Some(params.turn_id),
                        Some(params.interaction_id),
                    ),
                    Dispatch::Interaction(agent.binding()?, pending.native.clone(), response),
                )
            }
            _ => return Err(public_error(ErrorCode::UnsupportedMethod)),
        };
        let receipt = state
            .store
            .accept(principal, operation_id, &signature, details.clone())
            .map_err(storage_error)?;
        let operation = Operation {
            principal: principal.into(),
            receipt: receipt.clone(),
        };
        let runtime = self.clone();
        match dispatch {
            Dispatch::Create(profile, binding) => {
                state.creating += 1;
                tokio::spawn(async move {
                    runtime
                        .create_native(profile, binding, details.session_id, operation)
                        .await;
                });
            }
            Dispatch::Start(input, inspected_generation, previous) => {
                let turn_id = details.turn_id.expect("start reserved a turn ID");
                if previous.is_none()
                    && state
                        .store
                        .reserve_turn(&details.session_id, &turn_id)
                        .is_err()
                {
                    let mut operation = operation;
                    finish(
                        &state,
                        &mut operation,
                        OperationStatus::Failed,
                        Some(public_error(ErrorCode::InternalError)),
                    );
                    return Ok(operation.receipt);
                }
                let session = state
                    .sessions
                    .get_mut(&details.session_id)
                    .expect("session held for turn reservation");
                session.active = Some(ActiveTurn {
                    id: turn_id.clone(),
                    supersedes: previous,
                    native: None,
                    start: operation,
                    stop: None,
                    dispatched: false,
                    interrupt_target: None,
                });
                session.generation += 1;
                let changed = session.set_turn(Turn {
                    turn_id: turn_id.clone(),
                    status: TurnStatus::Starting,
                    failure_code: None,
                    reported_model: None,
                });
                state.commit(&details.session_id, vec![changed], None);
                tokio::spawn(async move {
                    runtime
                        .start_native(
                            details.session_id,
                            turn_id,
                            input,
                            recovery_generation.or(inspected_generation),
                        )
                        .await;
                });
            }
            Dispatch::Stop => {
                let session = state
                    .sessions
                    .get_mut(&details.session_id)
                    .expect("stop checked session");
                let turn = session.active.as_mut().expect("stop checked turn");
                turn.stop = Some(operation);
                let withdrawn = !turn.dispatched;
                let id = turn.id.clone();
                let changed = session.set_turn(Turn {
                    turn_id: id,
                    status: TurnStatus::Stopping,
                    failure_code: None,
                    reported_model: None,
                });
                state.commit(&details.session_id, vec![changed], None);
                if withdrawn {
                    self.close_turn(
                        &mut state,
                        &details.session_id,
                        TurnStatus::Stopped,
                        Some(reason(ErrorReason::StaleTurn)),
                    );
                } else {
                    self.schedule_stop(&mut state, &details.session_id);
                }
            }
            Dispatch::Interaction(binding, native, answer) => {
                let interaction_id = details.interaction_id.expect("respond checked interaction");
                let session = state
                    .sessions
                    .get_mut(&details.session_id)
                    .expect("respond checked session");
                let pending = session
                    .interactions
                    .get_mut(&interaction_id)
                    .expect("respond checked pending state");
                pending.dispatching = Some(operation);
                tokio::spawn(async move {
                    runtime
                        .respond_native(details.session_id, interaction_id, binding, native, answer)
                        .await;
                });
            }
        }
        Ok(receipt)
    }

    fn validate_recovery(
        &self,
        state: &State,
        params: &TurnContinueAfterUnknownParams,
    ) -> Result<u64> {
        let session = state
            .sessions
            .get(&params.session_id)
            .filter(|session| !session.history_out_of_scope)
            .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        let agent = self.require_action(
            Some(&session.snapshot.session.profile_id),
            Action::ContinueAfterUnknown,
        )?;
        if session.snapshot.revision != params.expected_revision {
            return Err(reason(ErrorReason::StaleRevision));
        }
        if !session.can_recover() {
            return Err(reason(ErrorReason::SessionBusy));
        }
        if !session
            .snapshot
            .turn
            .as_ref()
            .is_some_and(|turn| turn.turn_id == params.previous_turn_id)
            || state
                .store
                .active_turn(&params.session_id)
                .map_err(storage_error)?
                .is_none_or(|(turn, _)| turn != params.previous_turn_id.as_str())
        {
            return Err(reason(ErrorReason::StaleTurn));
        }
        Ok(agent.binding()?.generation)
    }

    fn validate_start(
        &self,
        state: &mut State,
        peer: &ConnectionID,
        session_id: Id,
        revision: &Id,
        input: TurnInput,
        previous: Option<Id>,
    ) -> Result<(OperationDetails, Dispatch)> {
        if input.text.len() > MAX_PROMPT_BYTES {
            return Err(public_error(ErrorCode::ResourceExhausted));
        }
        let session = state
            .sessions
            .get(&session_id)
            .filter(|session| !session.history_out_of_scope)
            .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        let profile_id = Some(&session.snapshot.session.profile_id);
        let agent = self.require_action(profile_id, input.action())?;
        let inspected_generation = if input.model.is_some() {
            let client = &state.peers[peer];
            if !client
                .methods
                .as_ref()
                .is_some_and(|methods| methods.contains(&Method::AgentInspect))
            {
                return Err(public_error(ErrorCode::UnsupportedMethod));
            }
            let (generation, models) = client
                .inspected_profiles
                .get(&agent.profile.id)
                .ok_or_else(|| reason(ErrorReason::AgentCapabilityUnavailable))?;
            if !agent.is_current(*generation)
                || !models.iter().any(|option| input.matches_model(option))
            {
                return Err(reason(ErrorReason::AgentCapabilityUnavailable));
            }
            Some(*generation)
        } else {
            None
        };
        if !session.loaded || session.native_history_stale {
            self.require_action(profile_id, Action::ResumeSession)?;
        }
        if session.lease_releasing {
            state
                .sessions
                .get_mut(&session_id)
                .expect("checked session")
                .retry_release_check();
            return Err(reason(ErrorReason::SessionBusy));
        }
        if session.active.is_some()
            || session.preparing
            || session
                .snapshot
                .turn
                .as_ref()
                .is_some_and(|turn| !is_terminal(turn.status) && previous.is_none())
        {
            return Err(reason(ErrorReason::SessionBusy));
        }
        if revision != &session.snapshot.revision {
            return Err(reason(ErrorReason::StaleRevision));
        }
        if session.history_retracted {
            return Err(reason(ErrorReason::SessionBusy));
        }
        if session.workspace_changed {
            return Err(reason(ErrorReason::WorkspaceChanged));
        }
        let workspace = session
            .workspace
            .as_ref()
            .ok_or_else(|| reason(ErrorReason::WorkspaceMissing))?;
        workspace.verify()?;
        Ok((
            details(session_id, Some(new_id()), None),
            Dispatch::Start(input, inspected_generation, previous),
        ))
    }
}

fn existing(
    state: &State,
    principal: &str,
    id: &Id,
    signature: &[u8],
) -> Result<Option<OperationReceipt>> {
    let Some(record) = state.store.get(principal, id).map_err(storage_error)? else {
        return Ok(None);
    };
    if record.expired() {
        return Err(public_error(ErrorCode::OperationExpired));
    }
    if record.intent != signature {
        return Err(public_error(ErrorCode::Conflict));
    }
    Ok(Some(record.receipt))
}

fn details(session_id: Id, turn_id: Option<Id>, interaction_id: Option<Id>) -> OperationDetails {
    OperationDetails {
        session_id,
        turn_id,
        interaction_id,
    }
}

pub(super) fn mark_dispatch(state: &State, operation: &mut Operation) -> bool {
    operation.receipt.status = OperationStatus::InProgress;
    state
        .store
        .update(&operation.principal, &operation.receipt)
        .is_ok()
}

pub(super) fn finish(
    state: &State,
    operation: &mut Operation,
    status: OperationStatus,
    error: Option<WireError>,
) {
    operation.receipt.status = status;
    operation.receipt.error = error;
    let _ = state.store.update(&operation.principal, &operation.receipt);
}

pub(super) fn terminal_operation(status: OperationStatus) -> bool {
    matches!(
        status,
        OperationStatus::Succeeded | OperationStatus::Failed | OperationStatus::OutcomeUnknown
    )
}
