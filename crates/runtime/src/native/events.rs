use omuvo_agent_core::{
    Action, Event, InteractionHandle, InteractionResolution, InteractionResponse, TimelineUpdate,
    TurnIdentity,
};
use omuvo_protocol::{
    Change, ClosureOutcome, ErrorReason, Id, Interaction, OperationStatus, TextStatus,
    TimelineItem, TurnStatus,
};

use super::projection::{assistant_status, interaction_id, project_timeline_update};
use crate::{
    Runtime,
    agents::Binding,
    new_id, reason,
    state::{Pending, Session},
};

const MAX_INTERACTIONS: usize = 4;
const MAX_INTERACTION_BYTES: usize = 5_000;

impl Runtime {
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
}
