use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use omuvo_agent_core::Action;
use omuvo_codex_adapter::{Error as NativeError, InteractionResponse as NativeResponse, RequestId};
use omuvo_protocol::{
    ApprovalDecision, Change, ClosureOutcome, ErrorCode, ErrorReason, Id, Interaction,
    InteractionResponse, OperationDetails, OperationReceipt, OperationStatus, Question, Request,
    Turn, TurnStatus, WireError,
};

use crate::{
    ConnectionID, Runtime, Workspace,
    agents::{CLAUDE, Error as AgentError},
    native::{failure_code, interaction_id, is_terminal, native_error},
    new_id, public_error, reason,
    state::{ActiveTurn, Operation, Result, Session, State},
    storage_error,
    store::intent,
};

const MAX_PROMPT_BYTES: usize = 8192;
const MAX_FRESH_SESSIONS: usize = 16;
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

enum Dispatch {
    Create(Id),
    Start(String),
    Stop,
    Interaction(RequestId, NativeResponse),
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
        if let Request::TurnStart { params, .. } = &request {
            self.load(&params.session_id).await?;
        }

        let mut state = self.state();
        if !state.peers.contains_key(peer) {
            return Err(public_error(ErrorCode::Unauthenticated));
        }
        if let Some(receipt) = existing(&state, principal, &operation_id, &signature)? {
            return Ok(receipt);
        }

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
                    Dispatch::Create(agent.profile.id.clone()),
                )
            }
            Request::TurnStart { params, .. } => {
                if params.text.as_str().len() > MAX_PROMPT_BYTES {
                    return Err(public_error(ErrorCode::ResourceExhausted));
                }
                let session = state
                    .sessions
                    .get(&params.session_id)
                    .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
                let profile_id = Some(&session.snapshot.session.profile_id);
                self.require_action(profile_id, Action::StartTurn)?;
                if !session.loaded {
                    self.require_action(profile_id, Action::ResumeSession)?;
                }
                if session.active.is_some()
                    || session.lease_releasing
                    || session.preparing
                    || session
                        .snapshot
                        .turn
                        .as_ref()
                        .is_some_and(|turn| !is_terminal(turn.status))
                {
                    return Err(reason(ErrorReason::SessionBusy));
                }
                if params.expected_revision != session.snapshot.revision {
                    return Err(reason(ErrorReason::StaleRevision));
                }
                let workspace = session.workspace.as_ref().ok_or_else(|| {
                    reason(if session.workspace_changed {
                        ErrorReason::WorkspaceChanged
                    } else {
                        ErrorReason::WorkspaceMissing
                    })
                })?;
                workspace.verify()?;
                (
                    details(params.session_id, Some(new_id()), None),
                    Dispatch::Start(params.text.as_str().into()),
                )
            }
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
                self.require_action(Some(&session.snapshot.session.profile_id), Action::Respond)?;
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
                let response = check_response(&pending.projection, params.response)?;
                (
                    details(
                        params.session_id,
                        Some(params.turn_id),
                        Some(params.interaction_id),
                    ),
                    Dispatch::Interaction(pending.native.clone(), response),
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
            Dispatch::Create(profile) => {
                state.creating += 1;
                tokio::spawn(async move {
                    runtime
                        .create_native(profile, details.session_id, operation)
                        .await;
                });
            }
            Dispatch::Start(text) => {
                let turn_id = details.turn_id.expect("start reserved a turn ID");
                if state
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
                    native: None,
                    start: operation,
                    stop: None,
                    dispatched: false,
                    launched: false,
                    prompt: (session.snapshot.session.profile_id.as_str() == CLAUDE)
                        .then(|| text.clone()),
                });
                session.generation += 1;
                let changed = session.set_turn(Turn {
                    turn_id: turn_id.clone(),
                    status: TurnStatus::Starting,
                    failure_code: None,
                });
                state.commit(&details.session_id, vec![changed], None);
                tokio::spawn(async move {
                    runtime
                        .start_native(details.session_id, turn_id, text)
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
            Dispatch::Interaction(native, answer) => {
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
                        .respond_native(details.session_id, interaction_id, native, answer)
                        .await;
                });
            }
        }
        Ok(receipt)
    }

    async fn create_native(&self, profile: Id, session_id: Id, mut operation: Operation) {
        let agent = self.require_action(Some(&profile), Action::CreateSession);
        {
            let mut state = self.state();
            if let Err(error) = self.0.workspace.verify() {
                finish(&state, &mut operation, OperationStatus::Failed, Some(error));
                state.creating -= 1;
                return;
            }
            if !mark_dispatch(&state, &mut operation) {
                state.creating -= 1;
                return;
            }
        }
        let result = match &agent {
            Ok(agent) => agent.backend.create(&self.0.workspace.path).await,
            Err(error) => Err(AgentError::Failed(error.clone())),
        };
        let mut state = self.state();
        state.creating -= 1;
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
                    self.summary(
                        &agent
                            .expect("a returned session belongs to an Agent")
                            .profile,
                        session_id.clone(),
                        &native,
                        false,
                    ),
                    workspace,
                );
                session.loaded = true;
                session.fresh = true;
                session.last_write = Some(Instant::now());
                state.sessions.insert(session_id, session);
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

    async fn start_native(&self, session_id: Id, turn_id: Id, text: String) {
        let (native, workspace, profile_id, loaded, generation) = {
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
            session.preparing = true;
            (
                session.native.clone(),
                workspace,
                session.snapshot.session.profile_id.clone(),
                session.loaded,
                session.generation,
            )
        };
        let preparation = self.prepare(&native, &workspace, &profile_id, loaded).await;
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
                session.last_write = Some(Instant::now());
            }
            let Some(active) = session.active.as_mut() else {
                return;
            };
            if let Err(error) = preparation {
                self.close_turn(&mut state, &session_id, TurnStatus::Failed, Some(error));
                return;
            }
            let mut start = active.start.clone();
            if !mark_dispatch(&state, &mut start) {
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
        }

        let result = match self.require_action(Some(&profile_id), Action::StartTurn) {
            Ok(agent) => {
                agent
                    .backend
                    .start_turn(&native, turn_id.as_str(), &text, &workspace.path)
                    .await
            }
            Err(error) => Err(AgentError::Failed(error)),
        };
        match result {
            Ok(Some(turn))
                if profile_id.as_str() == CLAUDE && turn.status == Some(TurnStatus::Starting) =>
            {
                let mut state = self.state();
                if let Some(active) = state
                    .sessions
                    .get_mut(&session_id)
                    .and_then(|session| session.active.as_mut())
                    .filter(|active| active.id == turn_id)
                {
                    active.launched = true;
                    self.schedule_stop(&mut state, &session_id);
                }
            }
            Ok(Some(turn)) => {
                self.confirm_start_for(&session_id, &turn.id, Some(&turn_id));
                if let Some(status) = turn.status.filter(|status| is_terminal(*status)) {
                    self.complete_turn(&session_id, &turn.id, status);
                }
            }
            Ok(None) | Err(AgentError::OutcomeUnknown) => {
                self.lose_turn_for(&session_id, Some(&turn_id))
            }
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
        profile_id: &Id,
        loaded: bool,
    ) -> Result<()> {
        workspace.verify()?;
        self.0.workspace.verify()?;
        if loaded {
            return Ok(());
        }
        let agent = self.require_action(Some(profile_id), Action::ResumeSession)?;
        let record = agent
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
        workspace.verify()
    }

    pub(crate) fn confirm_start(&self, session_id: &Id, native: &str) {
        self.confirm_start_for(session_id, native, None);
    }

    pub(crate) fn confirm_start_for(&self, session_id: &Id, native: &str, expected: Option<&Id>) {
        let mut state = self.state();
        let Some(active) = state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
        else {
            return;
        };
        if !active.dispatched
            || active.native.is_some()
            || expected.is_some_and(|id| id != &active.id)
        {
            return;
        }
        if state
            .store
            .bind_turn(session_id, &active.id, native)
            .is_err()
        {
            return;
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
        let status = if active.stop.is_some() {
            TurnStatus::Stopping
        } else {
            TurnStatus::Running
        };
        let id = active.id.clone();
        let user = active
            .prompt
            .take()
            .map(|text| self.claude_user_item(session_id, &id, &text));
        let changed = session.set_turn(Turn {
            turn_id: id,
            status,
            failure_code: None,
        });
        let mut changes = vec![changed];
        if let Some(user) = user {
            changes.push(session.upsert(user));
        }
        state.commit(session_id, changes, None);
        self.schedule_stop(&mut state, session_id);
    }

    pub(crate) fn complete_turn(&self, session_id: &Id, native: &str, status: TurnStatus) {
        let mut state = self.state();
        if state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
            .is_some_and(|turn| turn.native.as_deref() == Some(native))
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
        }
    }

    pub(crate) fn lose_turn(&self, session_id: &Id) {
        self.lose_turn_for(session_id, None);
    }

    pub(crate) fn unconfirmed_turn(&self, session_id: &Id, turn_id: &Id, status: TurnStatus) {
        let mut state = self.state();
        if !state
            .sessions
            .get(session_id)
            .and_then(|session| session.active.as_ref())
            .is_some_and(|turn| turn.id == *turn_id && turn.dispatched && turn.native.is_none())
        {
            return;
        }
        let error = match status {
            TurnStatus::Stopped => Some(reason(ErrorReason::StaleTurn)),
            TurnStatus::Failed => Some(reason(ErrorReason::AgentUnavailable)),
            _ => None,
        };
        self.close_turn(&mut state, session_id, status, error);
    }

    fn lose_turn_for(&self, session_id: &Id, expected: Option<&Id>) {
        let mut state = self.state();
        if expected.is_none_or(|id| {
            state
                .sessions
                .get(session_id)
                .and_then(|session| session.active.as_ref())
                .is_some_and(|active| &active.id == id)
        }) {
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
        let claude = session.snapshot.session.profile_id.as_str() == CLAUDE;
        let status = if status == TurnStatus::Unknown {
            status
        } else {
            let finalized = match (claude, turn.native.as_deref()) {
                (true, Some(native)) => {
                    state.store.finalize_claude_turn(session_id, native, status)
                }
                _ => state.store.release_turn(session_id),
            };
            if finalized.is_ok() {
                status
            } else {
                TurnStatus::Unknown
            }
        };
        let mut changes = vec![session.set_turn(Turn {
            turn_id: turn.id.clone(),
            status,
            failure_code: failure_code(status),
        })];
        if session.snapshot.session.profile_id.as_str() == CLAUDE
            && let Some(change) = Self::settle_claude_text(session, session_id, &turn.id, status)
        {
            changes.push(change);
        }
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
        let claude_launched =
            session.snapshot.session.profile_id.as_str() == CLAUDE && active.launched;
        let native_turn = active
            .native
            .clone()
            .or_else(|| claude_launched.then(|| active.id.as_str().to_owned()));
        let Some(native_turn) = native_turn else {
            return;
        };
        let Some(mut stop) = active
            .stop
            .clone()
            .filter(|stop| stop.receipt.status == OperationStatus::Accepted)
        else {
            return;
        };
        if !mark_dispatch(state, &mut stop) {
            return;
        }
        let native_session = session.native.clone();
        let profile_id = session.snapshot.session.profile_id.clone();
        if let Some(active) = state
            .sessions
            .get_mut(session_id)
            .and_then(|session| session.active.as_mut())
        {
            active.stop = Some(stop.clone());
        }
        let runtime = self.clone();
        let session_id = session_id.clone();
        tokio::spawn(async move {
            let result = match runtime.require_action(Some(&profile_id), Action::StopTurn) {
                Ok(agent) => agent.backend.interrupt(&native_session, &native_turn).await,
                Err(error) => Err(AgentError::Failed(error)),
            };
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
            .is_some_and(|stop| stop.receipt.operation_id == operation.receipt.operation_id)
        {
            return;
        }
        active.stop = None;
        let turn_id = active.id.clone();
        let changed = session.set_turn(Turn {
            turn_id,
            status: TurnStatus::Running,
            failure_code: None,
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
            .is_some_and(|stop| stop.receipt.operation_id == operation.receipt.operation_id)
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
        native: RequestId,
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
            if let Some(pending) = state
                .sessions
                .get_mut(&session)
                .and_then(|session| session.interactions.get_mut(&interaction))
            {
                pending.dispatching = Some(operation.clone());
            }
            operation
        };
        let result = match self.codex() {
            Some(adapter) => adapter.respond(&native, response).await,
            None => Err(NativeError::Unavailable),
        };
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
        error: Option<NativeError>,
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
            .is_some_and(|active| active.receipt.operation_id == operation.receipt.operation_id)
        {
            return;
        }
        match error {
            Some(error) if error != NativeError::OutcomeUnknown => {
                pending.dispatching = None;
                finish_error(&state, &mut operation, error);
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

fn finish_error(state: &State, operation: &mut Operation, error: NativeError) {
    if error == NativeError::OutcomeUnknown {
        finish(state, operation, OperationStatus::OutcomeUnknown, None);
    } else {
        finish(
            state,
            operation,
            OperationStatus::Failed,
            Some(native_error(error)),
        );
    }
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
