use omuvo_agent_core::{NativeItem, TimelineUpdate, TurnIdentity};
use omuvo_protocol::{
    Change, ErrorCode, Id, Interaction, TextStatus, TimelineItem, Turn, TurnStatus,
};
use sha2::{Digest, Sha256};

use crate::{
    state::{Result, Session, item_id},
    storage_error,
};

pub(crate) fn project_timeline_update(
    session: &mut Session,
    session_id: &Id,
    turn_id: &Id,
    update: TimelineUpdate,
) -> Option<Change> {
    match update {
        TimelineUpdate::Item(item) => Some(session.upsert(project_item(session_id, turn_id, item))),
        TimelineUpdate::Text { item, text } => {
            let id = derived_id(session_id, item.domain, &item.value);
            append_item_delta(session, turn_id, id, &text)
        }
        TimelineUpdate::Model(model) => session.set_reported_model(turn_id, &model),
    }
}

fn append_item_delta(session: &mut Session, turn: &Id, id: Id, delta: &str) -> Option<Change> {
    let item = session
        .snapshot
        .timeline
        .items
        .iter_mut()
        .find(|item| item_id(item) == &id)?;
    let (text, truncated) = match item {
        TimelineItem::Assistant {
            turn_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::ReasoningSummary {
            turn_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Plan {
            turn_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Tool {
            turn_id,
            text: Some(text),
            truncated,
            ..
        } if turn_id == turn => (text, truncated),
        _ => return None,
    };
    let additional = cut(delta, 4096usize.saturating_sub(text.len()));
    let became_truncated = !*truncated && additional.len() < delta.len();
    *truncated |= became_truncated;
    if additional.is_empty() && !became_truncated {
        return None;
    }
    text.push_str(additional);
    Some(Change::ItemTextAppended {
        item_id: id,
        text: additional.into(),
        truncated: *truncated,
    })
}

pub(super) fn assistant_status(status: TurnStatus) -> TextStatus {
    match status {
        TurnStatus::Completed => TextStatus::Completed,
        TurnStatus::Stopped => TextStatus::Cancelled,
        TurnStatus::Failed => TextStatus::Failed,
        _ => TextStatus::Unknown,
    }
}

pub(super) fn same_turn_context(previous: Option<&Turn>, incoming: Option<&Turn>) -> bool {
    match (previous, incoming) {
        (Some(previous), Some(incoming)) => {
            previous.turn_id == incoming.turn_id
                && previous.status == incoming.status
                && previous.failure_code == incoming.failure_code
        }
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn history_turn(
    store: &crate::store::Store,
    session_id: &Id,
    identity: &TurnIdentity,
    status: TurnStatus,
    active_public_turn: Option<&str>,
) -> Result<(Id, Option<TurnStatus>)> {
    let native = &identity.native_id;
    let public = store
        .turn_id(session_id, native)
        .map_err(storage_error)?
        .or_else(|| {
            identity
                .public_hint
                .as_ref()
                .filter(|hint| Some(hint.as_str()) == active_public_turn)
                .cloned()
        })
        .unwrap_or_else(|| derived_id(session_id, "turn", native));
    let observed = if is_terminal(status) {
        None
    } else {
        store
            .observed_turn_status(session_id, native)
            .map_err(storage_error)?
    };
    Ok((public, observed))
}

pub(crate) fn project_history_item(
    session: &Id,
    turn: &Id,
    item: NativeItem,
    observed: Option<TurnStatus>,
) -> TimelineItem {
    let mut item = project_item(session, turn, item);
    if let (Some(observed), TimelineItem::Assistant { status, .. }) = (observed, &mut item) {
        *status = assistant_status(observed);
    }
    item
}

pub(crate) fn project_item(session: &Id, turn: &Id, native: NativeItem) -> TimelineItem {
    let id = derived_id(session, native.key.domain, &native.key.value);
    let mut projection = native.projection;
    let turn_id = match &mut projection {
        TimelineItem::User { turn_id, .. }
        | TimelineItem::Assistant { turn_id, .. }
        | TimelineItem::ReasoningSummary { turn_id, .. }
        | TimelineItem::Plan { turn_id, .. }
        | TimelineItem::Tool { turn_id, .. }
        | TimelineItem::Diff { turn_id, .. }
        | TimelineItem::Attachment { turn_id, .. }
        | TimelineItem::Unknown { turn_id, .. } => turn_id,
    };
    *turn_id = turn.clone();
    match &mut projection {
        TimelineItem::User {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Assistant {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::ReasoningSummary {
            item_id,
            text,
            truncated,
            ..
        }
        | TimelineItem::Plan {
            item_id,
            text,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(text, 4096, truncated);
        }
        TimelineItem::Tool {
            item_id,
            text,
            title,
            tool_kind,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(title, 256, truncated);
            trim_text(tool_kind, 128, truncated);
            if let Some(text) = text {
                trim_text(text, 4096, truncated);
            }
        }
        TimelineItem::Diff {
            item_id,
            text,
            path_label,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(text, 4096, truncated);
            *path_label = None;
        }
        TimelineItem::Attachment {
            item_id,
            label,
            media_type,
            truncated,
            ..
        } => {
            *item_id = id;
            trim_text(label, 256, truncated);
            if let Some(media_type) = media_type {
                trim_text(media_type, 128, truncated);
            }
        }
        TimelineItem::Unknown {
            item_id,
            label,
            truncated,
            ..
        } => {
            *item_id = id;
            if let Some(label) = label {
                trim_text(label, 256, truncated);
            }
        }
    }
    projection
}

fn trim_text(text: &mut String, bytes: usize, truncated: &mut bool) {
    if text.len() > bytes {
        *truncated = true;
        text.truncate(text.floor_char_boundary(bytes));
    }
}

pub(crate) fn derived_id(session: &Id, domain: &str, native: &str) -> Id {
    let mut digest = Sha256::new();
    digest.update(session.as_str().as_bytes());
    digest.update(domain.as_bytes());
    digest.update(native.as_bytes());
    Id::new(format!("{:x}", digest.finalize())).expect("digest is nonempty")
}

pub(super) fn cut(value: &str, bytes: usize) -> &str {
    &value[..value.floor_char_boundary(bytes.min(value.len()))]
}

pub(crate) fn is_terminal(status: TurnStatus) -> bool {
    matches!(
        status,
        TurnStatus::Completed | TurnStatus::Stopped | TurnStatus::Failed
    )
}

pub(crate) fn failure_code(status: TurnStatus) -> Option<ErrorCode> {
    (status == TurnStatus::Failed).then_some(ErrorCode::InternalError)
}

pub(crate) fn interaction_id(interaction: &Interaction) -> &Id {
    match interaction {
        Interaction::Approval { interaction_id, .. }
        | Interaction::Input { interaction_id, .. } => interaction_id,
    }
}
