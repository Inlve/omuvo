use std::collections::HashSet;
use std::fmt;

use schemars::JsonSchema;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};

pub const MAX_CONTROL_MESSAGE_BYTES: usize = 65_536;
pub const MAX_CONTROL_DEPTH: usize = 32;
pub const MAX_HISTORY_PAGE_ITEMS: usize = 32;
pub const MAX_HISTORY_PAGE_BYTES: usize = 28 * 1024;
pub const MAX_PROMPT_BYTES: usize = 8192;
pub const MAX_IMAGE_BYTES: usize = 32 * 1024;
pub const MAX_IMAGE_DIMENSION: usize = 2048;
pub const MAX_AGENT_MODELS: usize = 32;
pub const MAX_AGENT_EFFORTS: usize = 8;
pub const MAX_AGENT_COMMANDS: usize = 32;
pub const MAX_AGENT_OPTION_BYTES: usize = 128;
pub const MAX_WORKBENCH_STATE_BYTES: usize = 32 * 1024;
pub const MAX_SAVED_WORKSPACES: usize = 32;
pub const MAX_SAVED_PROJECTS: usize = 128;
pub const MAX_SAVED_ASSIGNMENTS: usize = 256;
pub const MAX_SAVED_POSITIONS: usize = 64;
pub const MAX_SAVED_DRAFTS: usize = 16;
pub const MAX_SAVED_OFFSET: i64 = 1_000_000;
pub const MAX_SAVED_LABEL_BYTES: usize = 128;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

macro_rules! string_type {
    ($name:ident, $predicate:expr, $($schema:tt)*) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, JsonSchema)]
        #[serde(transparent)]
        pub struct $name(#[schemars($($schema)*)] String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, &'static str> {
                let value = value.into();
                if ($predicate)(&value) { Ok(Self(value)) } else { Err(concat!("invalid ", stringify!($name))) }
            }

            pub fn as_str(&self) -> &str { &self.0 }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
            }
        }
    };
}

string_type!(Id, |value: &str| !value.is_empty(), length(min = 1));
string_type!(
    Prompt,
    |value: &str| !value.trim().is_empty(),
    regex(
        pattern =
            r"[^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]"
    )
);
string_type!(
    Sequence,
    |value: &str| (value == "0"
        || (!value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())))
        && value.parse::<u64>().is_ok(),
    regex(pattern = r"^(0|[1-9][0-9]{0,19})$")
);
string_type!(
    UtcTimestamp,
    valid_utc_timestamp,
    regex(
        pattern = r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\.[0-9]{3}Z$"
    )
);

fn valid_utc_timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 24 {
        return false;
    }
    for (index, byte) in bytes.iter().copied().enumerate() {
        let valid = match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            19 => byte == b'.',
            23 => byte == b'Z',
            _ => byte.is_ascii_digit(),
        };
        if !valid {
            return false;
        }
    }
    let year: u16 = value[..4].parse().expect("four digits fit in u16");
    let month: u8 = value[5..7].parse().expect("two digits fit in u8");
    let day: u8 = value[8..10].parse().expect("two digits fit in u8");
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
        && &value[11..13] < "24"
        && &value[14..16] < "60"
        && &value[17..19] < "60"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct PositiveSafeInteger(#[schemars(range(min = 1, max = 9_007_199_254_740_991u64))] u64);

impl PositiveSafeInteger {
    pub fn new(value: u64) -> Option<Self> {
        (1..=MAX_SAFE_INTEGER)
            .contains(&value)
            .then_some(Self(value))
    }
    pub fn get(self) -> u64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for PositiveSafeInteger {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(u64::deserialize(deserializer)?)
            .ok_or_else(|| de::Error::custom("expected positive safe integer"))
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct SafeInteger(
    #[schemars(range(min = -9_007_199_254_740_991i64, max = 9_007_199_254_740_991i64))] i64,
);

impl SafeInteger {
    pub fn new(value: i64) -> Option<Self> {
        (value.unsigned_abs() <= MAX_SAFE_INTEGER).then_some(Self(value))
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for SafeInteger {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(i64::deserialize(deserializer)?)
            .ok_or_else(|| de::Error::custom("expected safe integer"))
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    InvalidRequest,
    ResourceExhausted,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidRequest => "invalid_request",
            Self::ResourceExhausted => "resource_exhausted",
        })
    }
}

impl std::error::Error for DecodeError {}

impl DecodeError {
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::InvalidRequest => ErrorCode::InvalidRequest,
            Self::ResourceExhausted => ErrorCode::ResourceExhausted,
        }
    }
}

pub fn decode_message(bytes: &[u8]) -> Result<Message, DecodeError> {
    decode_message_with_limit(bytes, MAX_CONTROL_MESSAGE_BYTES)
}

pub fn decode_message_with_limit(bytes: &[u8], max_bytes: usize) -> Result<Message, DecodeError> {
    if bytes.len() > max_bytes {
        return Err(DecodeError::ResourceExhausted);
    }
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let value = StrictValue(0)
        .deserialize(&mut parser)
        .map_err(|_| DecodeError::InvalidRequest)?;
    parser.end().map_err(|_| DecodeError::InvalidRequest)?;
    let message = Message::deserialize(&value).map_err(|_| DecodeError::InvalidRequest)?;
    let canonical = serde_json::to_value(&message).map_err(|_| DecodeError::InvalidRequest)?;
    if value != canonical || !message.valid_shape() {
        return Err(DecodeError::InvalidRequest);
    }
    Ok(message)
}

impl Message {
    fn valid_shape(&self) -> bool {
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

struct StrictValue(usize);

impl<'de> DeserializeSeed<'de> for StrictValue {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for StrictValue {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an unambiguous JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.into()))
    }
    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        if value.unsigned_abs() > MAX_SAFE_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        if value > MAX_SAFE_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Value, E> {
        Err(E::custom("v1 numbers must use safe integer literals"))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Value, A::Error> {
        if self.0 >= MAX_CONTROL_DEPTH {
            return Err(de::Error::custom("excessive nesting"));
        }
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element_seed(Self(self.0 + 1))? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        if self.0 >= MAX_CONTROL_DEPTH {
            return Err(de::Error::custom("excessive nesting"));
        }
        let mut entries = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if entries.contains_key(&key) {
                return Err(de::Error::custom("duplicate member"));
            }
            entries.insert(key, map.next_value_seed(Self(self.0 + 1))?);
        }
        Ok(Value::Object(entries))
    }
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
