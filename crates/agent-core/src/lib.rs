use std::path::PathBuf;

use omuvo_protocol::{Id, TurnStatus, UtcTimestamp};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    ListHistory,
    ReadHistory,
    CreateSession,
    ResumeSession,
    StartTurn,
    StopTurn,
    Respond,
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
}

pub struct NativeSessionPage {
    pub sessions: Vec<NativeSession>,
    pub next_cursor: Option<String>,
}

pub struct NativeTurn {
    pub id: String,
    pub status: Option<TurnStatus>,
}
