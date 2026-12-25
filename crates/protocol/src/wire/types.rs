use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use super::scalars::{Id, PositiveSafeInteger, Prompt, SafeInteger, Sequence, UtcTimestamp};

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

macro_rules! object {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? } $(optional { $($opt:ident : $opt_ty:ty),* $(,)? })?) => {
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $(pub $field: $ty,)*
            $($(
                #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                pub $opt: Option<$opt_ty>,
            )*)?
        }
    };
}

macro_rules! string_enum {
    ($name:ident, $rename:literal, $($variant:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema)]
        #[serde(rename_all = $rename)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
        }
    };
}

string_enum!(RequestKind, "lowercase", Request);
string_enum!(ResponseKind, "lowercase", Response);
string_enum!(EventKind, "lowercase", Event);
string_enum!(
    TurnStatus,
    "camelCase",
    Starting,
    Running,
    Stopping,
    Completed,
    Stopped,
    Failed,
    Unknown
);
string_enum!(
    TextStatus,
    "camelCase",
    Streaming,
    Completed,
    Failed,
    Cancelled,
    Unknown
);
string_enum!(
    StepStatus,
    "camelCase",
    Pending,
    Running,
    Completed,
    Unknown
);
string_enum!(Earlier, "camelCase", None, Omitted, Unknown);
string_enum!(ApprovalDecision, "camelCase", AcceptOnce, Decline, Cancel);
string_enum!(
    ClosureOutcome,
    "camelCase",
    Responded,
    Expired,
    Withdrawn,
    Unknown
);
string_enum!(
    ResetReason,
    "snake_case",
    CursorExpired,
    EpochChanged,
    ViewChanged
);
string_enum!(
    OperationStatus,
    "camelCase",
    Accepted,
    InProgress,
    Succeeded,
    Failed,
    OutcomeUnknown
);
string_enum!(
    ErrorCode,
    "snake_case",
    InvalidRequest,
    HandshakeRequired,
    IncompatibleVersion,
    UnsupportedMethod,
    Unauthenticated,
    Forbidden,
    NotFound,
    Conflict,
    ResourceExhausted,
    Unavailable,
    InternalError,
    OperationExpired
);
string_enum!(
    ErrorReason,
    "snake_case",
    InvalidCursor,
    InvalidAnswer,
    SessionMissing,
    StaleRevision,
    SessionBusy,
    NativeSessionOccupied,
    WorkspaceMissing,
    WorkspaceChanged,
    StaleTurn,
    TurnAlreadyCompleted,
    InteractionClosed,
    InteractionExpired,
    InteractionDecisionDenied,
    AgentCapabilityUnavailable,
    AgentUnavailable
);

impl ErrorReason {
    pub const fn category(self) -> ErrorCode {
        match self {
            Self::InvalidCursor | Self::InvalidAnswer => ErrorCode::InvalidRequest,
            Self::SessionMissing => ErrorCode::NotFound,
            Self::StaleRevision
            | Self::SessionBusy
            | Self::NativeSessionOccupied
            | Self::WorkspaceMissing
            | Self::WorkspaceChanged
            | Self::StaleTurn
            | Self::TurnAlreadyCompleted
            | Self::InteractionClosed
            | Self::InteractionExpired => ErrorCode::Conflict,
            Self::InteractionDecisionDenied => ErrorCode::Forbidden,
            Self::AgentCapabilityUnavailable => ErrorCode::UnsupportedMethod,
            Self::AgentUnavailable => ErrorCode::Unavailable,
        }
    }
}

object!(ErrorDetails {
    reason: ErrorReason,
});
object!(WireError { code: ErrorCode, } optional { message: String, details: ErrorDetails, });
object!(HelloParams { supported_versions: Vec<Id>, requested_capabilities: Vec<Id>, });
object!(AgentInspectParams { profile_id: Id });
object!(OperationGetParams { operation_id: Id });
object!(SessionListParams {} optional { cursor: Id, archived: bool, limit: PositiveSafeInteger, });
object!(SessionCreateParams {} optional { profile_id: Id, workspace_id: Id, });
object!(SessionSubscribeParams { session_id: Id, } optional { cursor: Id, });
object!(SessionHistoryParams {
    session_id: Id,
    before_item_id: Id,
});
object!(SessionUnsubscribeParams {
    subscription_id: Id,
});
object!(WorkbenchReadParams {});
object!(WorkbenchSaveParams { expected_revision: Id, } optional { state: WorkbenchState, });
object!(TurnStartParams {
    session_id: Id,
    expected_revision: Id,
    text: Prompt,
} optional { model: Id, effort: Id, });
object!(TurnStartImageParams {
    session_id: Id,
    expected_revision: Id,
    text: Prompt,
    png_base64: String,
} optional { model: Id, effort: Id, });
object!(TurnContinueAfterUnknownParams {
    session_id: Id,
    previous_turn_id: Id,
    expected_revision: Id,
    text: Prompt,
});
object!(TurnStopParams {
    session_id: Id,
    turn_id: Id,
});
object!(InteractionRespondParams {
    session_id: Id,
    turn_id: Id,
    interaction_id: Id,
    response: InteractionResponse,
});
object!(Answer { question_id: Id, values: Vec<Id>, });

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InteractionResponse {
    Approval { decision: ApprovalDecision },
    Input { answers: Vec<Answer> },
}

macro_rules! requests {
    ($( $method:ident = $name:literal : $params:ty $(, $op:ident)? ; )+) => {
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
        #[serde(tag = "method", rename_all_fields = "camelCase", deny_unknown_fields)]
        pub enum Request {
            $(
                #[serde(rename = $name)]
                $method { kind: RequestKind, request_id: Id, params: $params, $($op: Id,)? },
            )+
        }
    };
}

requests! {
    Hello = "Protocol.hello": HelloParams;
    AgentInspect = "Agent.inspect": AgentInspectParams;
    OperationGet = "Operation.get": OperationGetParams;
    SessionList = "Session.list": SessionListParams;
    SessionCreate = "Session.create": SessionCreateParams, operation_id;
    SessionSubscribe = "Session.subscribe": SessionSubscribeParams;
    SessionHistory = "Session.history": SessionHistoryParams;
    SessionUnsubscribe = "Session.unsubscribe": SessionUnsubscribeParams;
    TurnStart = "Turn.start": TurnStartParams, operation_id;
    TurnStartImage = "Turn.startImage": TurnStartImageParams, operation_id;
    TurnContinueAfterUnknown = "Turn.continueAfterUnknown": TurnContinueAfterUnknownParams, operation_id;
    TurnStop = "Turn.stop": TurnStopParams, operation_id;
    InteractionRespond = "Interaction.respond": InteractionRespondParams, operation_id;
    WorkbenchRead = "Workbench.read": WorkbenchReadParams;
    WorkbenchSave = "Workbench.save": WorkbenchSaveParams;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, JsonSchema)]
pub enum Capability {
    #[serde(rename = "Agent.inspect")]
    AgentInspect,
    #[serde(rename = "Operation.get")]
    OperationGet,
    #[serde(rename = "Session.list")]
    SessionList,
    #[serde(rename = "Session.create")]
    SessionCreate,
    #[serde(rename = "Session.subscribe")]
    SessionSubscribe,
    #[serde(rename = "Session.history")]
    SessionHistory,
    #[serde(rename = "Session.unsubscribe")]
    SessionUnsubscribe,
    #[serde(rename = "Turn.start")]
    TurnStart,
    #[serde(rename = "Turn.startImage")]
    TurnStartImage,
    #[serde(rename = "Turn.continueAfterUnknown")]
    TurnContinueAfterUnknown,
    #[serde(rename = "Turn.stop")]
    TurnStop,
    #[serde(rename = "Interaction.respond")]
    InteractionRespond,
    #[serde(rename = "Workbench.read")]
    WorkbenchRead,
    #[serde(rename = "Workbench.save")]
    WorkbenchSave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum Version {
    #[serde(rename = "1")]
    V1,
}

object!(Limits {
    max_control_message_bytes: PositiveSafeInteger,
});
pub const AGENT_PROFILES_CAPABILITY: &str = "Agent.profiles";
pub const AGENT_PROFILE_STATUS_CAPABILITY: &str = "Agent.profileStatus";
pub const SESSION_ACTIVITY_CAPABILITY: &str = "Session.activity";
pub const SESSION_MODEL_CAPABILITY: &str = "Session.model";

string_enum!(ActivityAttention, "lowercase", Approval, Input);
object!(SessionActivity { session_id: Id, } optional {
    turn_id: Id,
    status: TurnStatus,
    attention: ActivityAttention,
});

object!(AgentProfile {
    profile_id: Id,
    agent_kind: String,
    label: String,
});
string_enum!(ToolPolicy, "snake_case", ReadOnly, AskRead, Disabled);
string_enum!(
    CatalogStatus,
    "lowercase",
    Available,
    Unsupported,
    Unavailable,
    Partial
);
object!(ModelOption {
    model: Id,
    label: String,
    efforts: Vec<Id>,
    image: bool,
});
object!(AgentInspectResult {
    profile_id: Id,
    policy: ToolPolicy,
    tools: bool,
    mcp: bool,
    skills: bool,
    commands: Vec<Id>,
    models: Vec<ModelOption>,
    model_status: CatalogStatus,
});
object!(ProfileStatus {
    profile_id: Id,
    agent_kind: String,
    label: String,
    available: bool,
    capabilities: Vec<Capability>,
    history_unavailable: bool,
});
object!(HelloResult {
    version: Version, capabilities: Vec<Capability>, limits: Limits,
} optional {
    profiles: Vec<AgentProfile>,
    profile_status: Vec<ProfileStatus>,
    activity: Vec<SessionActivity>,
});
object!(SessionListResult { sessions: Vec<SessionSummary>, } optional {
    next_cursor: Id,
    profile_status: Vec<ProfileStatus>,
});
object!(SessionSummary {
    session_id: Id, profile_id: Id, agent_kind: String, title: String, archived: bool,
} optional {
    created_at: UtcTimestamp, updated_at: UtcTimestamp, workspace_id: Id, workspace_label: String,
    configured_model: Id,
});

object!(SessionSubscribeResult {
    subscription_id: Id,
    epoch: Id,
    seq: Sequence,
    cursor: Id,
    view: SubscriptionView,
});

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SubscriptionView {
    Snapshot {
        snapshot: Box<SessionSnapshot>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        reset_reason: Option<ResetReason>,
    },
    Resume {},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(try_from = "bool", into = "bool")]
#[schemars(schema_with = "true_schema")]
pub struct Closed;

impl TryFrom<bool> for Closed {
    type Error = &'static str;

    fn try_from(value: bool) -> Result<Self, Self::Error> {
        if value {
            Ok(Self)
        } else {
            Err("expected true")
        }
    }
}

impl From<Closed> for bool {
    fn from(_: Closed) -> Self {
        true
    }
}

fn true_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"const": true})
}

object!(SessionUnsubscribeResult {
    subscription_id: Id,
    closed: Closed,
});
object!(SessionSnapshot {
    session: SessionSummary, revision: Id, interactions: Vec<Interaction>, timeline: Timeline,
} optional { turn: Turn, });
object!(Turn { turn_id: Id, status: TurnStatus, } optional { failure_code: ErrorCode, reported_model: Id, });
object!(Timeline { items: Vec<TimelineItem>, earlier: Earlier, });
object!(SessionHistoryResult {
    session_id: Id,
    before_item_id: Id,
    timeline: Timeline,
});
object!(WorkbenchResult { revision: Id, } optional { state: WorkbenchState, });
object!(WorkbenchState {
    workspaces: Vec<SavedWorkspace>,
    assignments: Vec<SavedAssignment>,
    layout: SavedLayout,
    positions: Vec<SavedPosition>,
} optional { last_session_id: Id, drafts: Vec<SavedDraft>, });
object!(SavedWorkspace { id: Id, name: String, projects: Vec<SavedProject>, });
object!(SavedProject {
    id: Id,
    name: String,
});
object!(SavedAssignment { session_id: Id, workspace_id: Id, } optional { project_id: Id, });
object!(SavedLayout {
    sidebar_width: PositiveSafeInteger,
    reading_width: PositiveSafeInteger,
    sidebar_position: String,
    show_reviews: bool,
    show_library: bool,
    show_quota: bool,
    order: String,
    show_unassigned: bool,
    show_dates: bool,
    send_shortcut: String,
});
object!(SavedPosition {
    session_id: Id,
    item_id: Id,
    offset: SafeInteger,
});
object!(SavedDraft {
    session_id: Id,
    text: Prompt,
});
object!(ChoiceOption { value: Id, label: String, } optional { description: String, });

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Question {
    FreeText {
        question_id: Id,
        prompt: String,
    },
    SingleChoice {
        question_id: Id,
        prompt: String,
        options: Vec<ChoiceOption>,
    },
    MultipleChoice {
        question_id: Id,
        prompt: String,
        options: Vec<ChoiceOption>,
    },
}

macro_rules! interaction {
    ($($variant:ident { $extra:ident : $ty:ty }),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
        #[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase", deny_unknown_fields)]
        pub enum Interaction {
            $($variant {
                interaction_id: Id,
                turn_id: Id,
                title: String,
                #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                reason: Option<String>,
                #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                expires_at: Option<UtcTimestamp>,
                $extra: $ty,
            },)+
        }
    };
}

interaction! { Approval { allowed_decisions: Vec<ApprovalDecision> }, Input { questions: Vec<Question> } }

object!(PlanStep {
    text: String,
    status: StepStatus,
});

macro_rules! timeline_items {
    ($( $variant:ident { $( $field:ident : $ty:ty, )* } $(optional { $( $opt:ident : $opt_ty:ty, )* })? ; )+) => {
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
        #[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase", deny_unknown_fields)]
        pub enum TimelineItem {
            $($variant {
                item_id: Id, turn_id: Id, status: TextStatus, truncated: bool,
                $( $field: $ty, )*
                $($(
                    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                    $opt: Option<$opt_ty>,
                )*)?
            },)+
        }

        impl TimelineItem {
            pub fn item_id(&self) -> &Id {
                match self {
                    $(Self::$variant { item_id, .. } => item_id,)+
                }
            }
        }
    };
}

timeline_items! {
    User { text: String, };
    Assistant { text: String, };
    ReasoningSummary { text: String, };
    Plan { text: String, } optional { steps: Vec<PlanStep>, };
    Tool { title: String, tool_kind: String, } optional { text: String, exit_code: SafeInteger, };
    Diff { text: String, } optional { path_label: String, };
    Attachment { label: String, } optional { media_type: String, };
    Unknown {} optional { label: String, };
}

object!(OperationDetails {
    session_id: Id,
} optional { turn_id: Id, interaction_id: Id, });
object!(OperationReceipt { operation_id: Id, status: OperationStatus, query_until: UtcTimestamp, }
    optional { details: OperationDetails, error: WireError, });

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ResponseResult {
    Hello(HelloResult),
    AgentInspect(AgentInspectResult),
    SessionList(SessionListResult),
    Subscribe(SessionSubscribeResult),
    History(SessionHistoryResult),
    Unsubscribe(SessionUnsubscribeResult),
    Receipt(OperationReceipt),
    Workbench(Box<WorkbenchResult>),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Response {
    Success(SuccessResponse),
    Error(ErrorResponse),
}

object!(SuccessResponse {
    kind: ResponseKind,
    request_id: Id,
    result: ResponseResult,
});
object!(ErrorResponse {
    kind: ResponseKind,
    request_id: Id,
    error: WireError,
});

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Change {
    SessionUpdated {
        session: SessionSummary,
        revision: Id,
    },
    TurnSet {
        turn: Turn,
        revision: Id,
    },
    ItemUpserted {
        item: TimelineItem,
    },
    ItemTextAppended {
        item_id: Id,
        text: String,
        truncated: bool,
    },
    TimelineTrimmed {
        item_ids: Vec<Id>,
        earlier: Earlier,
    },
    InteractionOpened {
        interaction: Interaction,
    },
    InteractionClosed {
        interaction_id: Id,
        outcome: ClosureOutcome,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        operation_id: Option<Id>,
    },
}

object!(ChangeData { session_id: Id, changes: Vec<Change>, });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum EventName {
    #[serde(rename = "Session.changed")]
    SessionChanged,
}

object!(Event {
    kind: EventKind,
    event: EventName,
    subscription_id: Id,
    epoch: Id,
    seq: Sequence,
    cursor: Id,
    data: ChangeData,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum ActivityEventName {
    #[serde(rename = "Session.activity")]
    SessionActivity,
}

object!(ActivityEvent {
    kind: EventKind,
    event: ActivityEventName,
    data: SessionActivity,
});

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Message {
    Request(Request),
    Response(Response),
    Event(Event),
    Activity(ActivityEvent),
}

impl Request {
    pub fn request_id(&self) -> &Id {
        match self {
            Self::Hello { request_id, .. }
            | Self::AgentInspect { request_id, .. }
            | Self::OperationGet { request_id, .. }
            | Self::SessionList { request_id, .. }
            | Self::SessionCreate { request_id, .. }
            | Self::SessionSubscribe { request_id, .. }
            | Self::SessionHistory { request_id, .. }
            | Self::SessionUnsubscribe { request_id, .. }
            | Self::TurnStart { request_id, .. }
            | Self::TurnStartImage { request_id, .. }
            | Self::TurnContinueAfterUnknown { request_id, .. }
            | Self::TurnStop { request_id, .. }
            | Self::InteractionRespond { request_id, .. }
            | Self::WorkbenchRead { request_id, .. }
            | Self::WorkbenchSave { request_id, .. } => request_id,
        }
    }

    pub fn method(&self) -> Option<crate::Method> {
        use crate::Method;
        match self {
            Self::Hello { .. } => None,
            Self::AgentInspect { .. } => Some(Method::AgentInspect),
            Self::OperationGet { .. } => Some(Method::OperationGet),
            Self::SessionList { .. } => Some(Method::SessionList),
            Self::SessionCreate { .. } => Some(Method::SessionCreate),
            Self::SessionSubscribe { .. } => Some(Method::SessionSubscribe),
            Self::SessionHistory { .. } => Some(Method::SessionHistory),
            Self::SessionUnsubscribe { .. } => Some(Method::SessionUnsubscribe),
            Self::TurnStart { .. } => Some(Method::TurnStart),
            Self::TurnStartImage { .. } => Some(Method::TurnStartImage),
            Self::TurnContinueAfterUnknown { .. } => Some(Method::TurnContinueAfterUnknown),
            Self::TurnStop { .. } => Some(Method::TurnStop),
            Self::InteractionRespond { .. } => Some(Method::InteractionRespond),
            Self::WorkbenchRead { .. } => Some(Method::WorkbenchRead),
            Self::WorkbenchSave { .. } => Some(Method::WorkbenchSave),
        }
    }
}
