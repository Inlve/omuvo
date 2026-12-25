use std::collections::BTreeMap;

use omuvo_agent_core::{InteractionHandle, InteractionResponse as NativeResponse};
use omuvo_protocol::{
    ApprovalDecision, Change, ClosureOutcome, ErrorReason, Id, Interaction, InteractionResponse,
    OperationStatus, Question,
};

use super::{CONFIRM_TIMEOUT, finish, mark_dispatch};
use crate::{
    Runtime,
    agents::{Binding, Error as AgentError},
    native::interaction_id,
    reason,
    state::{Operation, Result},
};

impl Runtime {
    pub(super) async fn respond_native(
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

    pub(crate) fn settle_interaction(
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
                session_state.interactions.remove(&interaction);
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

pub(crate) fn check_response(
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
                        *question_id == answer.question_id
                            && answer.values.len() == 1
                            && !answer.values[0].as_str().trim().is_empty()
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
