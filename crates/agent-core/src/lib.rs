use std::{collections::BTreeMap, path::PathBuf};

use omuvo_protocol::{
    Earlier, Id, Interaction, MAX_AGENT_OPTION_BYTES, ModelOption, TimelineItem, TurnStatus,
    UtcTimestamp,
};

mod capabilities;
mod supervision;
mod tool_history;
pub use capabilities::AdapterCapabilities;
pub use supervision::{
    SESSION_IDLE_TIMEOUT, SESSION_MAX_ACTIVE, SESSION_MAX_PROCESSES, SESSION_MAX_RESERVED,
    SESSION_MAX_TURNS_PER_PROCESS, TURN_DISPATCH_TIMEOUT, TurnTimeouts, TurnWatchdog,
};
pub use tool_history::ToolHistory;

pub fn reported_model(value: &str) -> Option<Id> {
    if value.len() > MAX_AGENT_OPTION_BYTES
        || !value.as_bytes().first()?.is_ascii_alphanumeric()
        || !value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'/' | b'+')
        })
        || value.contains("://")
        || value.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || [
                    "sk-",
                    "sk_",
                    "ghp_",
                    "gho_",
                    "github_pat_",
                    "xox",
                    "AIza",
                    "eyJ",
                ]
                .iter()
                .any(|prefix| part.starts_with(prefix))
        })
        || matches!(
            value.to_ascii_lowercase().as_str(),
            "unknown" | "default" | "synthetic" | "none" | "null" | "undefined"
        )
    {
        return None;
    }
    Id::new(value).ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    ListHistory,
    ReadHistory,
    CreateSession,
    ResumeSession,
    StartTurn,
    ContinueAfterUnknown,
    StartImage,
    StopTurn,
    Respond,
}

pub struct TurnInput {
    pub text: String,
    pub png_base64: Option<String>,
    pub model: Option<Id>,
    pub effort: Option<Id>,
}

impl TurnInput {
    pub fn action(&self) -> Action {
        if self.png_base64.is_some() {
            Action::StartImage
        } else {
            Action::StartTurn
        }
    }

    pub fn matches_model(&self, option: &ModelOption) -> bool {
        self.model.as_ref() == Some(&option.model)
            && self
                .effort
                .as_ref()
                .is_none_or(|effort| option.efforts.contains(effort))
            && (self.png_base64.is_none() || option.image)
    }
}

pub struct Profile {
    pub id: Id,
    pub agent_kind: &'static str,
    pub label: &'static str,
    pub actions: &'static [Action],
}

impl Profile {
    pub fn supports(&self, action: Action) -> bool {
        self.actions.contains(&action)
    }

    pub fn accepts(&self, requested: Option<&Id>) -> bool {
        requested.is_none_or(|id| id == &self.id)
    }
}

pub struct NativeSession {
    pub id: String,
    pub directory: Option<PathBuf>,
    pub title: Option<String>,
    pub created_at: Option<UtcTimestamp>,
    pub updated_at: Option<UtcTimestamp>,
    pub model: Option<Id>,
}

pub struct NativeSessionPage {
    pub sessions: Vec<NativeSession>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnIdentity {
    pub native_id: String,
    pub public_hint: Option<Id>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ItemKey {
    pub domain: &'static str,
    pub value: String,
}

#[derive(Clone, Debug)]
pub struct NativeItem {
    pub key: ItemKey,
    pub projection: TimelineItem,
}

pub struct NativeHistory {
    pub session: NativeSession,
    pub turns: Vec<NativeHistoryTurn>,
    pub earlier: Earlier,
}

pub struct NativeHistoryTurn {
    pub identity: TurnIdentity,
    pub status: TurnStatus,
    pub items: Vec<NativeItem>,
    pub allows_text_continuation: bool,
    pub model: Option<Id>,
}

#[derive(Debug)]
pub enum StartOutcome {
    Reported,
    Confirmed {
        turn: TurnIdentity,
        status: Option<TurnStatus>,
    },
    Dispatched {
        turn: TurnIdentity,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeError {
    Unavailable,
    Unsupported,
    Capacity,
    Busy,
    Missing,
    InvalidRequest,
    OutcomeUnknown,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct InteractionHandle(String);

impl InteractionHandle {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub enum InteractionResponse {
    Approve,
    Deny,
    Cancel,
    Reject,
    Answers(BTreeMap<String, Vec<String>>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InteractionResolution {
    Responded,
    Withdrawn,
    Unknown,
}

#[derive(Debug)]
pub enum TimelineUpdate {
    Item(NativeItem),
    Text { item: ItemKey, text: String },
    Model(Id),
}

#[derive(Debug)]
pub enum Event {
    Started {
        session_id: String,
        turn: TurnIdentity,
        user: Option<NativeItem>,
    },
    ModelReported {
        session_id: String,
        turn: TurnIdentity,
        model: Id,
    },
    Finished {
        session_id: String,
        turn: TurnIdentity,
        status: TurnStatus,
    },
    FinishedWithTimeline {
        session_id: String,
        turn: TurnIdentity,
        status: TurnStatus,
        updates: Vec<TimelineUpdate>,
    },
    Unconfirmed {
        session_id: String,
        turn: TurnIdentity,
        status: TurnStatus,
    },
    Item {
        session_id: String,
        turn: TurnIdentity,
        item: NativeItem,
    },
    Text {
        session_id: String,
        turn: TurnIdentity,
        item: ItemKey,
        text: String,
    },
    Released {
        session_id: String,
    },
    InteractionRequested {
        session_id: String,
        turn: TurnIdentity,
        handle: InteractionHandle,
        projection: Interaction,
    },
    InteractionResolved {
        session_id: String,
        handle: InteractionHandle,
        resolution: InteractionResolution,
    },
}

#[cfg(test)]
mod tests {
    use super::reported_model;

    #[test]
    fn reported_model_accepts_labels_and_rejects_private_or_placeholder_values() {
        for valid in ["gpt-5.4", "registry/vendor/model:tag", "model_name+variant"] {
            assert_eq!(reported_model(valid).unwrap().as_str(), valid);
        }
        for invalid in [
            "",
            "<synthetic>",
            "Default",
            "none",
            "model name",
            "模型",
            "model\n",
            "file:///private/model",
            "https://provider/model",
            "provider/../file",
            "provider//model",
            "/private/model",
            "provider/model?api_key=value",
            "service:secret@provider",
            "sk-fixture-value",
            "provider/github_pat_fixture-value",
            &"a".repeat(129),
        ] {
            assert!(reported_model(invalid).is_none());
        }
    }
}
