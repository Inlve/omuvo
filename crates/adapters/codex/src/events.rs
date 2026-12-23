use omuvo_agent_core::{
    Event, ItemKey, NativeHistory, NativeHistoryTurn, NativeItem, TurnIdentity, reported_model,
};
use omuvo_protocol::{Earlier, TextStatus, TimelineItem, TurnStatus};
use serde_json::Value;

use crate::{field, native_id, native_session, projection::project_item_with_status, turn_status};

const DELTA_BYTES: usize = 4096 + 4;

pub(crate) fn history(thread: &Value, requested: &str, paging: bool) -> Option<NativeHistory> {
    let session = native_session(thread).filter(|session| session.id == requested)?;
    let mut result = NativeHistory {
        session,
        turns: Vec::new(),
        earlier: if paging {
            Earlier::Unknown
        } else {
            Earlier::None
        },
    };
    let Some(turns) = thread["turns"].as_array().filter(|turns| !turns.is_empty()) else {
        return Some(result);
    };
    let turn_limit = if paging { 128 } else { 16 };
    let item_limit = if paging { 256 } else { 64 };
    result.earlier = if turns.len() > turn_limit {
        Earlier::Omitted
    } else {
        Earlier::Unknown
    };
    for native in &turns[turns.len().saturating_sub(turn_limit)..] {
        let Some(native_id) = native_id(native, "id") else {
            continue;
        };
        let mut turn = NativeHistoryTurn {
            identity: identity(native_id),
            status: turn_status(native).unwrap_or(TurnStatus::Unknown),
            items: Vec::new(),
            allows_text_continuation: false,
            model: None,
        };
        if let Some(items) = native["items"].as_array() {
            if items.len() > item_limit {
                result.earlier = Earlier::Omitted;
                if paging {
                    result.turns.clear();
                }
            }
            turn.items = items[items.len().saturating_sub(item_limit)..]
                .iter()
                .filter_map(|item| timeline_item(item, TextStatus::Completed))
                .collect();
        }
        result.turns.push(turn);
    }
    Some(result)
}

pub(crate) fn identity(native: &str) -> TurnIdentity {
    TurnIdentity {
        native_id: native.into(),
        public_hint: None,
    }
}

pub(crate) fn notification(method: &str, params: &Value) -> Option<Event> {
    let session_id = native_id(params, "threadId")?.to_owned();
    Some(match method {
        "turn/started" => Event::Started {
            session_id,
            turn: identity(native_id(&params["turn"], "id")?),
            user: None,
        },
        "turn/completed" => Event::Finished {
            session_id,
            turn: identity(native_id(&params["turn"], "id")?),
            status: turn_status(&params["turn"])?,
        },
        "model/rerouted" => Event::ModelReported {
            session_id,
            turn: identity(native_id(params, "turnId")?),
            model: reported_model(field(params, "toModel")?)?,
        },
        "item/started" | "item/completed" => Event::Item {
            session_id,
            turn: identity(native_id(params, "turnId")?),
            item: timeline_item(
                &params["item"],
                if method == "item/started" {
                    TextStatus::Streaming
                } else {
                    TextStatus::Completed
                },
            )?,
        },
        "item/agentMessage/delta"
        | "item/reasoning/summaryTextDelta"
        | "item/plan/delta"
        | "item/commandExecution/outputDelta" => {
            let delta = field(params, "delta")?;
            Event::Text {
                session_id,
                turn: identity(native_id(params, "turnId")?),
                item: key(native_id(params, "itemId")?),
                text: delta[..delta.floor_char_boundary(DELTA_BYTES.min(delta.len()))].into(),
            }
        }
        "thread/closed" => Event::Released { session_id },
        _ => return None,
    })
}

fn key(native: &str) -> ItemKey {
    ItemKey {
        domain: "item",
        value: native.into(),
    }
}

fn timeline_item(native: &Value, fallback: TextStatus) -> Option<NativeItem> {
    let key = key(native_id(native, "id")?);
    let mut projection = project_item_with_status(native, "pending", fallback)?;
    match &mut projection {
        TimelineItem::User {
            text, truncated, ..
        }
        | TimelineItem::Assistant {
            text, truncated, ..
        }
        | TimelineItem::ReasoningSummary {
            text, truncated, ..
        }
        | TimelineItem::Plan {
            text, truncated, ..
        } => trim_text(text, 4096, truncated),
        TimelineItem::Tool {
            text,
            title,
            tool_kind,
            truncated,
            ..
        } => {
            trim_text(title, 256, truncated);
            trim_text(tool_kind, 128, truncated);
            if let Some(text) = text {
                trim_text(text, 4096, truncated);
            }
        }
        TimelineItem::Diff {
            text,
            path_label,
            truncated,
            ..
        } => {
            trim_text(text, 4096, truncated);
            *path_label = None;
        }
        TimelineItem::Attachment {
            label,
            media_type,
            truncated,
            ..
        } => {
            trim_text(label, 256, truncated);
            if let Some(media_type) = media_type {
                trim_text(media_type, 128, truncated);
            }
        }
        TimelineItem::Unknown {
            label, truncated, ..
        } => {
            if let Some(label) = label {
                trim_text(label, 256, truncated);
            }
        }
    }
    Some(NativeItem { key, projection })
}

fn trim_text(text: &mut String, bytes: usize, truncated: &mut bool) {
    if text.len() > bytes {
        *truncated = true;
        text.truncate(text.floor_char_boundary(bytes));
    }
}
