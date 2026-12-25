use std::collections::HashSet;

use super::{
    MAX_AGENT_COMMANDS, MAX_AGENT_EFFORTS, MAX_AGENT_MODELS, MAX_AGENT_OPTION_BYTES,
    MAX_HISTORY_PAGE_BYTES, MAX_HISTORY_PAGE_ITEMS, MAX_IMAGE_BYTES, MAX_PROMPT_BYTES,
    MAX_SAVED_ASSIGNMENTS, MAX_SAVED_DRAFTS, MAX_SAVED_LABEL_BYTES, MAX_SAVED_OFFSET,
    MAX_SAVED_POSITIONS, MAX_SAVED_PROJECTS, MAX_SAVED_WORKSPACES, MAX_WORKBENCH_STATE_BYTES,
    scalars::Id,
    types::{
        AgentInspectResult, Capability, CatalogStatus, Change, InteractionResponse, Message,
        OperationStatus, ProfileStatus, Request, Response, ResponseResult, SavedAssignment,
        SavedLayout, SavedWorkspace, SessionActivity, SessionHistoryResult, SubscriptionView,
        TimelineItem, TurnStatus, WireError, WorkbenchState,
    },
};

impl Message {
    pub(super) fn valid_shape(&self) -> bool {
        match self {
            Self::Request(Request::WorkbenchSave { params, .. }) => params
                .state
                .as_ref()
                .is_none_or(WorkbenchState::valid_shape),
            Self::Request(Request::Hello { params, .. }) => {
                !params.supported_versions.is_empty()
                    && unique(params.supported_versions.iter())
                    && unique(params.requested_capabilities.iter())
            }
            Self::Request(Request::InteractionRespond { params, .. }) => {
                let InteractionResponse::Input { answers } = &params.response else {
                    return true;
                };
                !answers.is_empty()
                    && unique(answers.iter().map(|answer| &answer.question_id))
                    && answers
                        .iter()
                        .all(|answer| !answer.values.is_empty() && unique(answer.values.iter()))
            }
            Self::Request(Request::TurnStart { params, .. }) => {
                valid_turn_options(params.model.as_ref(), params.effort.as_ref())
            }
            Self::Request(Request::TurnStartImage { params, .. }) => {
                params.text.as_str().len() <= MAX_PROMPT_BYTES
                    && valid_image_base64(&params.png_base64)
                    && valid_turn_options(params.model.as_ref(), params.effort.as_ref())
            }
            Self::Request(Request::TurnContinueAfterUnknown { params, .. }) => {
                params.text.as_str().len() <= MAX_PROMPT_BYTES
            }
            Self::Response(Response::Error(response)) => response.error.valid_shape(),
            Self::Response(Response::Success(response)) => match &response.result {
                ResponseResult::Hello(hello) => {
                    valid_capabilities(&hello.capabilities)
                        && hello.profiles.as_ref().is_none_or(|profiles| {
                            !profiles.is_empty()
                                && unique(profiles.iter().map(|profile| &profile.profile_id))
                                && profiles.iter().all(|profile| {
                                    !profile.agent_kind.is_empty() && !profile.label.is_empty()
                                })
                        })
                        && hello.profile_status.as_ref().is_none_or(|profiles| {
                            valid_profile_status(profiles)
                                && profiles.iter().all(|profile| {
                                    profile
                                        .capabilities
                                        .iter()
                                        .all(|capability| hello.capabilities.contains(capability))
                                })
                        })
                        && hello.activity.as_ref().is_none_or(|activity| {
                            hello.capabilities.contains(&Capability::SessionList)
                                && hello.capabilities.contains(&Capability::SessionSubscribe)
                                && unique(activity.iter().map(|entry| &entry.session_id))
                                && activity
                                    .iter()
                                    .all(|entry| entry.status.is_some() && entry.valid_shape())
                        })
                }
                ResponseResult::SessionList(list) => {
                    list.profile_status
                        .as_deref()
                        .is_none_or(valid_profile_status)
                        && list
                            .sessions
                            .iter()
                            .all(|session| session.configured_model.is_none())
                }
                ResponseResult::Subscribe(result) => match &result.view {
                    SubscriptionView::Snapshot { snapshot, .. } => {
                        snapshot
                            .session
                            .configured_model
                            .as_ref()
                            .is_none_or(valid_agent_option_id)
                            && snapshot
                                .turn
                                .as_ref()
                                .and_then(|turn| turn.reported_model.as_ref())
                                .is_none_or(valid_agent_option_id)
                    }
                    SubscriptionView::Resume {} => true,
                },
                ResponseResult::History(history) => history.valid_shape(),
                ResponseResult::AgentInspect(inspection) => inspection.valid_shape(),
                ResponseResult::Workbench(workbench) => workbench
                    .state
                    .as_ref()
                    .is_none_or(WorkbenchState::valid_shape),
                ResponseResult::Receipt(receipt) => {
                    (receipt.status == OperationStatus::Failed) == receipt.error.is_some()
                        && receipt.error.as_ref().is_none_or(WireError::valid_shape)
                        && receipt.details.as_ref().is_none_or(|details| {
                            details.interaction_id.is_none() || details.turn_id.is_some()
                        })
                }
                _ => true,
            },
            Self::Event(event) => {
                !event.data.changes.is_empty()
                    && event.data.changes.iter().all(|change| match change {
                        Change::TurnSet { turn, .. } => turn
                            .reported_model
                            .as_ref()
                            .is_none_or(valid_agent_option_id),
                        Change::SessionUpdated { session, .. } => session
                            .configured_model
                            .as_ref()
                            .is_none_or(valid_agent_option_id),
                        _ => true,
                    })
            }
            Self::Activity(event) => event.data.valid_shape(),
            _ => true,
        }
    }
}

impl SessionHistoryResult {
    fn valid_shape(&self) -> bool {
        let items = &self.timeline.items;
        items.len() <= MAX_HISTORY_PAGE_ITEMS
            && unique(items.iter().map(TimelineItem::item_id))
            && items
                .iter()
                .all(|item| item.item_id() != &self.before_item_id)
            && serde_json::to_vec(items).is_ok_and(|bytes| bytes.len() <= MAX_HISTORY_PAGE_BYTES)
    }
}

impl AgentInspectResult {
    fn valid_shape(&self) -> bool {
        self.commands.len() <= MAX_AGENT_COMMANDS
            && unique(self.commands.iter())
            && self.commands.iter().all(valid_agent_option_id)
            && self.models.len() <= MAX_AGENT_MODELS
            && (!matches!(
                self.model_status,
                CatalogStatus::Unsupported | CatalogStatus::Unavailable
            ) || self.models.is_empty())
            && unique(self.models.iter().map(|option| &option.model))
            && self.models.iter().all(|option| {
                valid_agent_option_id(&option.model)
                    && valid_agent_option(&option.label)
                    && option.efforts.len() <= MAX_AGENT_EFFORTS
                    && unique(option.efforts.iter())
                    && option.efforts.iter().all(valid_agent_option_id)
            })
    }
}

impl WorkbenchState {
    pub fn valid_shape(&self) -> bool {
        self.layout.valid_shape()
            && self.workspaces.len() <= MAX_SAVED_WORKSPACES
            && self
                .workspaces
                .iter()
                .map(|workspace| workspace.projects.len())
                .sum::<usize>()
                <= MAX_SAVED_PROJECTS
            && unique(self.workspaces.iter().map(|workspace| &workspace.id))
            && unique(
                self.workspaces
                    .iter()
                    .flat_map(|workspace| &workspace.projects)
                    .map(|project| &project.id),
            )
            && self.workspaces.iter().all(SavedWorkspace::valid_shape)
            && self.assignments.len() <= MAX_SAVED_ASSIGNMENTS
            && unique(
                self.assignments
                    .iter()
                    .map(|assignment| &assignment.session_id),
            )
            && self
                .assignments
                .iter()
                .all(|assignment| self.valid_assignment(assignment))
            && self.positions.len() <= MAX_SAVED_POSITIONS
            && unique(self.positions.iter().map(|position| &position.session_id))
            && self.positions.iter().all(|position| {
                valid_saved_id(&position.session_id)
                    && valid_saved_id(&position.item_id)
                    && (-MAX_SAVED_OFFSET..=MAX_SAVED_OFFSET).contains(&position.offset.get())
            })
            && self.last_session_id.as_ref().is_none_or(valid_saved_id)
            && self.drafts.as_ref().is_none_or(|drafts| {
                drafts.len() <= MAX_SAVED_DRAFTS
                    && unique(drafts.iter().map(|draft| &draft.session_id))
                    && drafts.iter().all(|draft| {
                        valid_saved_id(&draft.session_id)
                            && draft.text.as_str().len() <= MAX_PROMPT_BYTES
                    })
            })
            && serde_json::to_vec(self).is_ok_and(|bytes| bytes.len() <= MAX_WORKBENCH_STATE_BYTES)
    }

    fn valid_assignment(&self, assignment: &SavedAssignment) -> bool {
        valid_saved_id(&assignment.session_id)
            && self.workspaces.iter().any(|workspace| {
                workspace.id == assignment.workspace_id
                    && assignment
                        .project_id
                        .as_ref()
                        .is_none_or(|id| workspace.projects.iter().any(|project| &project.id == id))
            })
    }
}

impl SavedWorkspace {
    fn valid_shape(&self) -> bool {
        valid_saved_id(&self.id)
            && valid_saved_label(&self.name)
            && self
                .projects
                .iter()
                .all(|project| valid_saved_id(&project.id) && valid_saved_label(&project.name))
    }
}

impl SavedLayout {
    fn valid_shape(&self) -> bool {
        (210..=400).contains(&self.sidebar_width.get())
            && (540..=960).contains(&self.reading_width.get())
            && matches!(self.sidebar_position.as_str(), "left" | "right")
            && matches!(self.order.as_str(), "recent" | "title")
            && matches!(self.send_shortcut.as_str(), "enter" | "modifier-enter")
    }
}

fn valid_saved_id(id: &Id) -> bool {
    valid_saved_label(id.as_str())
}

fn valid_saved_label(value: &str) -> bool {
    value.len() <= MAX_SAVED_LABEL_BYTES
        && !value.trim().is_empty()
        && !value.chars().any(char::is_control)
}

fn valid_agent_option(value: &str) -> bool {
    value.len() <= MAX_AGENT_OPTION_BYTES
        && !value.trim().is_empty()
        && !value.chars().any(char::is_control)
}

fn valid_agent_option_id(id: &Id) -> bool {
    valid_agent_option(id.as_str())
}

fn valid_turn_options(model: Option<&Id>, effort: Option<&Id>) -> bool {
    model.is_none_or(valid_agent_option_id)
        && effort.is_none_or(|effort| model.is_some() && valid_agent_option_id(effort))
}

impl SessionActivity {
    fn valid_shape(&self) -> bool {
        self.status.is_some() == self.turn_id.is_some()
            && (self.attention.is_none()
                || matches!(
                    self.status,
                    Some(TurnStatus::Starting | TurnStatus::Running | TurnStatus::Stopping)
                ))
    }
}

fn valid_capabilities(capabilities: &[Capability]) -> bool {
    unique(capabilities.iter())
        && (capabilities.contains(&Capability::OperationGet)
            || !capabilities.iter().any(|capability| {
                matches!(
                    capability,
                    Capability::SessionCreate
                        | Capability::TurnStart
                        | Capability::TurnStartImage
                        | Capability::TurnContinueAfterUnknown
                        | Capability::TurnStop
                        | Capability::InteractionRespond
                )
            }))
}

fn valid_image_base64(encoded: &str) -> bool {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let unpadded = encoded.trim_end_matches('=').as_bytes();
    let padding = encoded.len() - unpadded.len();
    encoded.len().is_multiple_of(4)
        && !unpadded.is_empty()
        && padding <= 2
        && encoded.len() / 4 * 3 - padding <= MAX_IMAGE_BYTES
        && unpadded.iter().all(|byte| ALPHABET.contains(byte))
        && (padding == 0
            || ALPHABET
                .iter()
                .position(|byte| byte == &unpadded[unpadded.len() - 1])
                .is_some_and(|value| value % (1 << (padding * 2)) == 0))
}

fn valid_profile_status(profiles: &[ProfileStatus]) -> bool {
    unique(profiles.iter().map(|profile| &profile.profile_id))
        && profiles.iter().all(|profile| {
            !profile.agent_kind.trim().is_empty()
                && !profile.label.trim().is_empty()
                && (profile.available || profile.capabilities.is_empty())
                && valid_capabilities(&profile.capabilities)
        })
}

impl WireError {
    fn valid_shape(&self) -> bool {
        self.details
            .as_ref()
            .is_none_or(|details| details.reason.category() == self.code)
    }
}

fn unique<T: Eq + std::hash::Hash>(values: impl Iterator<Item = T>) -> bool {
    let mut seen = HashSet::new();
    values.into_iter().all(|value| seen.insert(value))
}

#[cfg(test)]
mod image_tests {
    use super::{MAX_IMAGE_BYTES, valid_image_base64};

    #[test]
    fn canonical_base64_image_limit_uses_decoded_length() {
        let groups = "AAAA".repeat(MAX_IMAGE_BYTES / 3);
        assert!(valid_image_base64(&(groups.clone() + "AAA=")));
        assert!(!valid_image_base64(&(groups + "AAAA")));
        assert!(!valid_image_base64("AAA=\n"));
        assert!(!valid_image_base64("AAA"));
        assert!(!valid_image_base64("AAAA===="));
        assert!(!valid_image_base64("AA_="));
    }
}
