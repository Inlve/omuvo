use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use omuvo_agent_core::{
    Action, InteractionHandle, InteractionResponse as NativeResponse, NativeItem, StartOutcome,
    TimelineUpdate, TurnIdentity, TurnInput, reported_model,
};
use omuvo_protocol::{
    ApprovalDecision, Change, ClosureOutcome, ErrorCode, ErrorReason, Id, Interaction,
    InteractionResponse, MAX_PROMPT_BYTES, Method, OperationDetails, OperationReceipt,
    OperationStatus, Question, Request, Turn, TurnContinueAfterUnknownParams, TurnStatus,
    WireError,
};

use crate::{
    ConnectionID, Runtime, Workspace,
    agents::{Binding, Error as AgentError},
    native::{
        failure_code, finish_release, interaction_id, is_terminal, project_item,
        project_timeline_update,
    },
    new_id,
    prompt::validate_png,
    public_error, reason,
    state::{ActiveTurn, Operation, Result, Session, State},
    storage_error,
    store::intent,
};

const MAX_FRESH_SESSIONS: usize = 16;
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

enum Dispatch {
    Create(Id, Binding),
    Start(TurnInput, Option<u64>, Option<Id>),
    Stop,
    Interaction(Binding, InteractionHandle, NativeResponse),
}

enum Preparation {
    Reused,
    Resumed { model: Option<Id> },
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

    async fn create_native(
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

    async fn start_native(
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

    fn start_dispatch_unknown(&self, session_id: &Id, expected: &Id) {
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

    fn close_turn(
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

    fn schedule_stop(&self, state: &mut State, session_id: &Id) {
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

    async fn respond_native(
        &self,
        session: Id,
        interaction: Id,
        binding: Binding,
        native: InteractionHandle,
        response: NativeResponse,
    ) {
        let operation = {
            let mut state = self.state();
            let Some(mut operation) = state
                .sessions
                .get(&session)
                .and_then(|session| session.interactions.get(&interaction))
                .and_then(|pending| pending.dispatching.clone())
            else {
                return;
            };
            if !mark_dispatch(&state, &mut operation) {
                return;
            }
            let Some(session) = state.sessions.get_mut(&session) else {
                return;
            };
            let Some(pending) = session.interactions.get_mut(&interaction) else {
                return;
            };
            pending.dispatching = Some(operation.clone());
            operation
        };
        let result = binding.backend.respond(&native, response).await;
        if result.is_ok() {
            let core = std::sync::Arc::downgrade(&self.0);
            tokio::spawn(async move {
                tokio::time::sleep(CONFIRM_TIMEOUT).await;
                if let Some(core) = core.upgrade() {
                    Runtime(core).settle_interaction(session, interaction, operation, None);
                }
            });
        } else {
            self.settle_interaction(session, interaction, operation, result.err());
        }
    }

    fn settle_interaction(
        &self,
        session: Id,
        interaction: Id,
        mut operation: Operation,
        error: Option<AgentError>,
    ) {
        let mut state = self.state();
        let Some(session_state) = state.sessions.get_mut(&session) else {
            return;
        };
        let Some(pending) = session_state.interactions.get_mut(&interaction) else {
            return;
        };
        if !pending
            .dispatching
            .as_ref()
            .is_some_and(|active| active.same_dispatch(&operation))
        {
            return;
        }
        match error {
            Some(AgentError::Failed(error)) => {
                pending.dispatching = None;
                finish(&state, &mut operation, OperationStatus::Failed, Some(error));
            }
            _ => {
                session_state
                    .snapshot
                    .interactions
                    .retain(|current| interaction_id(current) != &interaction);
                finish(
                    &state,
                    &mut operation,
                    OperationStatus::OutcomeUnknown,
                    None,
                );
                state.commit(
                    &session,
                    vec![Change::InteractionClosed {
                        interaction_id: interaction,
                        outcome: ClosureOutcome::Unknown,
                        operation_id: None,
                    }],
                    None,
                );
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

fn mark_dispatch(state: &State, operation: &mut Operation) -> bool {
    operation.receipt.status = OperationStatus::InProgress;
    state
        .store
        .update(&operation.principal, &operation.receipt)
        .is_ok()
}

fn finish(
    state: &State,
    operation: &mut Operation,
    status: OperationStatus,
    error: Option<WireError>,
) {
    operation.receipt.status = status;
    operation.receipt.error = error;
    let _ = state.store.update(&operation.principal, &operation.receipt);
}

fn terminal_operation(status: OperationStatus) -> bool {
    matches!(
        status,
        OperationStatus::Succeeded | OperationStatus::Failed | OperationStatus::OutcomeUnknown
    )
}

fn check_response(
    interaction: &Interaction,
    response: InteractionResponse,
) -> Result<NativeResponse> {
    match (interaction, response) {
        (
            Interaction::Approval {
                allowed_decisions, ..
            },
            InteractionResponse::Approval { decision },
        ) => {
            if !allowed_decisions.contains(&decision) {
                return Err(reason(ErrorReason::InteractionDecisionDenied));
            }
            Ok(match decision {
                ApprovalDecision::AcceptOnce => NativeResponse::Approve,
                ApprovalDecision::Decline => NativeResponse::Deny,
                ApprovalDecision::Cancel => NativeResponse::Cancel,
            })
        }
        (Interaction::Input { questions, .. }, InteractionResponse::Input { answers }) => {
            if questions.len() != answers.len() {
                return Err(reason(ErrorReason::InvalidAnswer));
            }
            let mut result = BTreeMap::new();
            for answer in answers {
                let valid = questions.iter().any(|current| match current {
                    Question::FreeText { question_id, .. } => {
                        *question_id == answer.question_id && answer.values.len() == 1
                    }
                    Question::SingleChoice {
                        question_id,
                        options,
                        ..
                    } => {
                        *question_id == answer.question_id
                            && answer.values.len() == 1
                            && options
                                .iter()
                                .any(|option| option.value == answer.values[0])
                    }
                    Question::MultipleChoice {
                        question_id,
                        options,
                        ..
                    } => {
                        *question_id == answer.question_id
                            && !answer.values.is_empty()
                            && answer
                                .values
                                .iter()
                                .all(|value| options.iter().any(|option| &option.value == value))
                    }
                });
                if !valid {
                    return Err(reason(ErrorReason::InvalidAnswer));
                }
                if result
                    .insert(
                        answer.question_id.as_str().into(),
                        answer
                            .values
                            .into_iter()
                            .map(|value| value.as_str().into())
                            .collect(),
                    )
                    .is_some()
                {
                    return Err(reason(ErrorReason::InvalidAnswer));
                }
            }
            Ok(NativeResponse::Answers(result))
        }
        _ => Err(reason(ErrorReason::InvalidAnswer)),
    }
}
