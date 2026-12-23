use std::collections::{HashMap, VecDeque};

use hmac::{Hmac, Mac};
use omuvo_protocol::{
    Change, ChangeData, Earlier, ErrorCode, ErrorReason, Event, EventKind, EventName, Id,
    Interaction, Message, Method, OperationReceipt, ResetReason, Response, ResponseKind,
    ResponseResult, Sequence, SessionSnapshot, SessionSubscribeResult, SessionSummary,
    SubscriptionView, SuccessResponse, Timeline, TimelineItem, Turn, WireError,
};
use sha2::Sha256;
use tokio::sync::mpsc;

use crate::{Access, ConnectionID, new_id, public_error, reason, store::Store};

const MAX_CONNECTIONS: usize = 16;
const MAX_SUBSCRIPTIONS: usize = 8;
const MAX_REPLAY: usize = 64;
const MAX_TIMELINE_BYTES: usize = 28_000;
const MAX_TIMELINE_ITEMS: usize = 64;
const MAX_CACHED_SESSIONS: usize = 96;
pub(crate) const QUEUE_CAPACITY: usize = 96;

pub(crate) type Result<T> = std::result::Result<T, WireError>;

pub(crate) struct Peer {
    pub principal: String,
    pub access: Access,
    pub methods: Option<Vec<Method>>,
    pub reports_profile_status: bool,
    pub tx: mpsc::Sender<Message>,
    subscriptions: HashMap<Id, Id>,
}

pub(crate) struct State {
    pub store: Store,
    pub sessions: HashMap<Id, Session>,
    pub peers: HashMap<ConnectionID, Peer>,
    pub unavailable_profiles: Vec<omuvo_agent_core::Profile>,
    pub pages: VecDeque<Page>,
    pub creating: usize,
    cursor_key: String,
}

#[derive(Clone)]
pub(crate) struct Page {
    pub cursor: Id,
    pub principal: String,
    pub archived: bool,
    pub sources: VecDeque<(Id, Option<String>)>,
    pub fresh: Vec<Id>,
}

pub(crate) struct Session {
    pub native: String,
    pub workspace: Option<crate::Workspace>,
    pub snapshot: SessionSnapshot,
    pub last_native_snapshot: Option<SessionSnapshot>,
    pub history_retracted: bool,
    pub active: Option<ActiveTurn>,
    pub loaded: bool,
    pub native_history_stale: bool,
    pub generation: u64,
    pub preparing: bool,
    pub fresh: bool,
    pub workspace_changed: bool,
    pub last_access: std::time::Instant,
    pub last_write: Option<std::time::Instant>,
    pub lease_releasing: bool,
    pub lease_release_id: Option<Id>,
    pub lease_checking: bool,
    pub lease_checks: u8,
    pub interactions: HashMap<Id, Pending>,
    epoch: Id,
    seq: u64,
    history: VecDeque<Commit>,
    history_reset_at: Option<u64>,
}

pub(crate) struct ActiveTurn {
    pub id: Id,
    pub native: Option<String>,
    pub start: Operation,
    pub stop: Option<Operation>,
    pub dispatched: bool,
    pub interrupt_target: Option<String>,
}

impl ActiveTurn {
    pub fn matches(&self, turn: &omuvo_agent_core::TurnIdentity) -> bool {
        self.native.as_deref() == Some(turn.native_id.as_str())
            && turn
                .public_hint
                .as_ref()
                .is_none_or(|hint| hint == &self.id)
    }
}

#[derive(Clone)]
pub(crate) struct Operation {
    pub principal: String,
    pub receipt: OperationReceipt,
}

impl Operation {
    pub fn same_dispatch(&self, other: &Self) -> bool {
        self.principal == other.principal
            && self.receipt.operation_id == other.receipt.operation_id
            && self.receipt.details == other.receipt.details
    }
}

pub(crate) struct Pending {
    pub projection: Interaction,
    pub native: omuvo_agent_core::InteractionHandle,
    pub dispatching: Option<Operation>,
}

struct Commit {
    seq: u64,
    changes: Vec<Change>,
    recipient: Option<String>,
}

impl Peer {
    fn can_query_operations(&self) -> bool {
        self.methods
            .as_ref()
            .is_some_and(|methods| methods.contains(&Method::OperationGet))
    }
}

impl State {
    pub fn new(store: Store) -> rusqlite::Result<Self> {
        let cursor_key = store.cursor_key()?;
        Ok(Self {
            cursor_key,
            store,
            sessions: HashMap::new(),
            peers: HashMap::new(),
            unavailable_profiles: Vec::new(),
            pages: VecDeque::new(),
            creating: 0,
        })
    }

    pub fn connect(
        &mut self,
        principal: &str,
        access: Access,
    ) -> std::result::Result<(ConnectionID, mpsc::Receiver<Message>), ErrorCode> {
        if principal.is_empty() || principal.len() > 256 {
            return Err(ErrorCode::Unauthenticated);
        }
        if self.peers.len() >= MAX_CONNECTIONS {
            return Err(ErrorCode::ResourceExhausted);
        }
        let id = new_id();
        let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
        self.peers.insert(
            id.clone(),
            Peer {
                principal: principal.to_owned(),
                access,
                methods: None,
                reports_profile_status: false,
                tx,
                subscriptions: HashMap::new(),
            },
        );
        Ok((id, rx))
    }

    pub fn deliver(&mut self, peer: &ConnectionID, message: Message) -> bool {
        let delivered = self
            .peers
            .get(peer)
            .is_some_and(|peer| peer.tx.try_send(message).is_ok());
        if !delivered {
            self.peers.remove(peer);
        }
        delivered
    }

    pub fn cache_slot(&mut self) -> Result<()> {
        if self.sessions.len() + self.creating < MAX_CACHED_SESSIONS {
            return Ok(());
        }
        let victim = self
            .sessions
            .iter()
            .filter(|(id, session)| {
                !session.loaded
                    && !session.preparing
                    && !session.lease_releasing
                    && !session.fresh
                    && session.active.is_none()
                    && !self.has_subscriber(id)
            })
            .min_by_key(|(_, session)| session.last_access)
            .map(|(id, _)| id.clone());
        let victim = victim.ok_or_else(|| public_error(ErrorCode::ResourceExhausted))?;
        self.sessions.remove(&victim);
        Ok(())
    }

    pub(super) fn has_subscriber(&self, session: &Id) -> bool {
        self.peers
            .values()
            .any(|peer| peer.subscriptions.values().any(|target| target == session))
    }

    pub fn unsubscribe(&mut self, peer: &ConnectionID, subscription: &Id) {
        if let Some(peer) = self.peers.get_mut(peer) {
            peer.subscriptions.remove(subscription);
        }
    }

    pub fn subscribe(
        &mut self,
        peer_id: &ConnectionID,
        request: Id,
        session_id: &Id,
        cursor: Option<&Id>,
    ) -> Result<()> {
        let peer = self
            .peers
            .get(peer_id)
            .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
        if peer.subscriptions.len() >= MAX_SUBSCRIPTIONS {
            return Err(public_error(ErrorCode::ResourceExhausted));
        }
        let parsed = cursor
            .map(|cursor| self.parse_cursor(&peer.principal, session_id, cursor))
            .transpose()?;
        let session = self
            .sessions
            .get(session_id)
            .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        if session.fresh && session.lease_releasing {
            return Err(reason(ErrorReason::SessionBusy));
        }
        let subscription = new_id();
        let mut sequence = session.seq;
        let mut reset = None;
        let mut replay = Vec::new();
        if let Some((epoch, offset, operation_view)) = parsed {
            if epoch != session.epoch.as_str() {
                reset = Some(ResetReason::EpochChanged);
            } else if offset > session.seq {
                return Err(reason(ErrorReason::InvalidCursor));
            } else if operation_view != Some(peer.can_query_operations()) {
                reset = Some(ResetReason::ViewChanged);
            } else if session.history_retracted
                || session.history_reset_at.is_some_and(|reset| offset < reset)
                || session
                    .history
                    .front()
                    .is_some_and(|front| offset < front.seq.saturating_sub(1))
                || session.seq.saturating_sub(offset) >= peer.tx.capacity() as u64
            {
                reset = Some(ResetReason::CursorExpired);
            } else {
                sequence = offset;
                replay.extend(
                    session
                        .history
                        .iter()
                        .filter(|event| event.seq > offset)
                        .map(|event| {
                            self.event(peer, session_id, &session.epoch, &subscription, event)
                        }),
                );
            }
        }
        let view = if cursor.is_some() && reset.is_none() {
            SubscriptionView::Resume {}
        } else {
            SubscriptionView::Snapshot {
                snapshot: Box::new(session.snapshot.clone()),
                reset_reason: reset,
            }
        };
        let result = ResponseResult::Subscribe(SessionSubscribeResult {
            subscription_id: subscription.clone(),
            epoch: session.epoch.clone(),
            seq: seq(sequence),
            cursor: self.cursor(peer, session_id, &session.epoch, sequence),
            view,
        });
        let response = success(request, result);
        if !within_message_budget(&response) {
            return Err(public_error(ErrorCode::ResourceExhausted));
        }
        if self.deliver(peer_id, response) {
            if let Some(session) = self.sessions.get_mut(session_id) {
                session.last_access = std::time::Instant::now();
            }
            for event in replay {
                if !self.deliver(peer_id, event) {
                    return Ok(());
                }
            }
            if let Some(peer) = self.peers.get_mut(peer_id) {
                peer.subscriptions.insert(subscription, session_id.clone());
            }
        }
        Ok(())
    }

    pub fn validate_cursor(&self, peer: &Id, session: &Id, cursor: &Id) -> Result<()> {
        let peer = self
            .peers
            .get(peer)
            .ok_or_else(|| public_error(ErrorCode::Unauthenticated))?;
        self.parse_cursor(&peer.principal, session, cursor)
            .map(|_| ())
    }

    pub fn commit(&mut self, session_id: &Id, mut changes: Vec<Change>, recipient: Option<String>) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        if changes.is_empty() {
            return;
        }
        if let Some(trim) = session.trim() {
            changes.push(trim);
        }
        session.seq += 1;
        let epoch = session.epoch.clone();
        let commit = Commit {
            seq: session.seq,
            changes,
            recipient,
        };
        let mut messages = Vec::new();
        for (peer_id, peer) in &self.peers {
            for (sub, target) in &peer.subscriptions {
                if target == session_id {
                    messages.push((peer_id.clone(), sub.clone(), peer));
                }
            }
        }
        let deliveries: Vec<_> = messages
            .into_iter()
            .map(|(id, sub, peer)| {
                let event = self.event(peer, session_id, &epoch, &sub, &commit);
                (id, event)
            })
            .collect();
        if let Some(session) = self.sessions.get_mut(session_id) {
            if session.history.len() == MAX_REPLAY {
                session.history.pop_front();
            }
            session.history.push_back(commit);
        }
        for (peer, event) in deliveries {
            if within_message_budget(&event) {
                self.deliver(&peer, event);
            } else {
                self.peers.remove(&peer);
            }
        }
    }

    fn event(
        &self,
        peer: &Peer,
        session: &Id,
        epoch: &Id,
        subscription: &Id,
        commit: &Commit,
    ) -> Message {
        let mut changes = commit.changes.clone();
        if commit.recipient.as_deref() != Some(peer.principal.as_str())
            || !peer.can_query_operations()
        {
            for change in &mut changes {
                if let Change::InteractionClosed { operation_id, .. } = change {
                    *operation_id = None;
                }
            }
        }
        Message::Event(Event {
            kind: EventKind::Event,
            event: EventName::SessionChanged,
            subscription_id: subscription.clone(),
            epoch: epoch.clone(),
            seq: seq(commit.seq),
            cursor: self.cursor(peer, session, epoch, commit.seq),
            data: ChangeData {
                session_id: session.clone(),
                changes,
            },
        })
    }

    fn cursor(&self, peer: &Peer, session: &Id, epoch: &Id, sequence: u64) -> Id {
        let view = u8::from(peer.can_query_operations());
        let payload = format!("{}.{}.{view}", epoch.as_str(), sequence);
        let mut mac = self.mac(&peer.principal, session);
        mac.update(payload.as_bytes());
        Id::new(format!("{payload}.{:x}", mac.finalize().into_bytes())).expect("cursor is nonempty")
    }

    fn parse_cursor<'a>(
        &self,
        principal: &str,
        session: &Id,
        cursor: &'a Id,
    ) -> Result<(&'a str, u64, Option<bool>)> {
        let invalid = || reason(ErrorReason::InvalidCursor);
        let (payload, signature) = cursor.as_str().rsplit_once('.').ok_or_else(invalid)?;
        let (epoch, offset) = payload.split_once('.').ok_or_else(invalid)?;
        let bytes: [u8; 32] = parse_signature(signature).ok_or_else(invalid)?;
        let mut mac = self.mac(principal, session);
        mac.update(payload.as_bytes());
        mac.verify_slice(&bytes).map_err(|_| invalid())?;
        let (sequence, operation_view) = match offset.split_once('.') {
            None => (offset, None),
            Some((sequence, "0")) => (sequence, Some(false)),
            Some((sequence, "1")) => (sequence, Some(true)),
            Some(_) => return Err(invalid()),
        };
        let seq = sequence.parse::<u64>().map_err(|_| invalid())?;
        Ok((epoch, seq, operation_view))
    }

    fn mac(&self, principal: &str, session: &Id) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.cursor_key.as_bytes())
            .expect("HMAC accepts any key size");
        for field in [principal, session.as_str()] {
            mac.update(&(field.len() as u64).to_be_bytes());
            mac.update(field.as_bytes());
        }
        mac
    }
}

impl Session {
    pub fn new(
        native: String,
        summary: SessionSummary,
        workspace: Option<crate::Workspace>,
    ) -> Self {
        Self {
            native,
            workspace,
            snapshot: SessionSnapshot {
                session: summary,
                revision: new_id(),
                turn: None,
                interactions: Vec::new(),
                timeline: Timeline {
                    items: Vec::new(),
                    earlier: Earlier::Unknown,
                },
            },
            active: None,
            last_native_snapshot: None,
            history_retracted: false,
            loaded: false,
            native_history_stale: false,
            generation: 0,
            preparing: false,
            fresh: false,
            workspace_changed: false,
            last_access: std::time::Instant::now(),
            last_write: None,
            lease_releasing: false,
            lease_release_id: None,
            lease_checking: false,
            lease_checks: 0,
            interactions: HashMap::new(),
            epoch: new_id(),
            seq: 0,
            history: VecDeque::new(),
            history_reset_at: None,
        }
    }

    pub fn mark_history_reset(&mut self) {
        self.history_reset_at = Some(self.seq + 1);
    }

    pub fn set_turn(&mut self, turn: Turn) -> Change {
        self.snapshot.turn = Some(turn.clone());
        self.snapshot.revision = new_id();
        Change::TurnSet {
            turn,
            revision: self.snapshot.revision.clone(),
        }
    }

    pub fn upsert(&mut self, item: TimelineItem) -> Change {
        if let Some(previous) = self
            .snapshot
            .timeline
            .items
            .iter_mut()
            .find(|previous| item_id(previous) == item_id(&item))
        {
            *previous = item.clone();
        } else {
            self.snapshot.timeline.items.push(item.clone());
        }
        Change::ItemUpserted { item }
    }

    pub fn trim(&mut self) -> Option<Change> {
        let timeline = &mut self.snapshot.timeline;
        let mut item_ids = Vec::new();
        let mut bytes = serde_json::to_vec(&timeline.items).map_or(usize::MAX, |value| value.len());
        while !timeline.items.is_empty()
            && (timeline.items.len() > MAX_TIMELINE_ITEMS || bytes > MAX_TIMELINE_BYTES)
        {
            let first = timeline.items.remove(0);
            bytes =
                bytes.saturating_sub(serde_json::to_vec(&first).map_or(0, |value| value.len() + 1));
            item_ids.push(item_id(&first).clone());
        }
        if item_ids.is_empty() {
            None
        } else {
            timeline.earlier = Earlier::Omitted;
            Some(Change::TimelineTrimmed {
                item_ids,
                earlier: Earlier::Omitted,
            })
        }
    }
}

pub(crate) fn item_id(item: &TimelineItem) -> &Id {
    match item {
        TimelineItem::User { item_id, .. }
        | TimelineItem::Assistant { item_id, .. }
        | TimelineItem::ReasoningSummary { item_id, .. }
        | TimelineItem::Plan { item_id, .. }
        | TimelineItem::Tool { item_id, .. }
        | TimelineItem::Diff { item_id, .. }
        | TimelineItem::Attachment { item_id, .. }
        | TimelineItem::Unknown { item_id, .. } => item_id,
    }
}

fn seq(sequence: u64) -> Sequence {
    Sequence::new(sequence.to_string()).expect("valid sequence")
}

pub(crate) fn success(request_id: Id, result: ResponseResult) -> Message {
    Message::Response(Response::Success(SuccessResponse {
        kind: ResponseKind::Response,
        request_id,
        result,
    }))
}

pub(crate) fn within_message_budget(message: &Message) -> bool {
    serde_json::to_vec(message)
        .is_ok_and(|bytes| bytes.len() <= omuvo_protocol::MAX_CONTROL_MESSAGE_BYTES)
}

fn parse_signature(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 || !value.is_ascii() {
        return None;
    }
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_summary(session_id: Id) -> SessionSummary {
        SessionSummary {
            session_id,
            profile_id: Id::new("fixture").unwrap(),
            agent_kind: "fixture".into(),
            title: "Fixture".into(),
            archived: false,
            created_at: None,
            updated_at: None,
            workspace_id: None,
            workspace_label: None,
        }
    }

    #[test]
    fn changed_operation_visibility_resets_a_valid_cursor() {
        let path = std::env::temp_dir().join(format!("omuvo-projection-{}", new_id().as_str()));
        let mut state = State::new(Store::open(&path).unwrap()).unwrap();
        let session = new_id();
        let summary = fixture_summary(session.clone());
        state.sessions.insert(
            session.clone(),
            Session::new("native".into(), summary, None),
        );
        let (controller, mut events) = state.connect("owner", Access::Control).unwrap();
        state.peers.get_mut(&controller).unwrap().methods = Some(vec![Method::OperationGet]);
        state
            .subscribe(&controller, new_id(), &session, None)
            .unwrap();
        let initial = subscription_result(&mut events);
        state
            .subscribe(&controller, new_id(), &session, Some(&initial.cursor))
            .unwrap();
        assert!(matches!(
            subscription_result(&mut events).view,
            SubscriptionView::Resume {}
        ));

        let (observer, mut events) = state.connect("owner", Access::Observe).unwrap();
        state
            .subscribe(&observer, new_id(), &session, Some(&initial.cursor))
            .unwrap();
        assert!(matches!(
            subscription_result(&mut events).view,
            SubscriptionView::Snapshot {
                reset_reason: Some(ResetReason::ViewChanged),
                ..
            }
        ));
        drop(state);
        std::fs::remove_dir_all(path).unwrap();
    }

    fn subscription_result(events: &mut mpsc::Receiver<Message>) -> SessionSubscribeResult {
        let Message::Response(Response::Success(response)) = events.try_recv().unwrap() else {
            panic!("expected response");
        };
        let ResponseResult::Subscribe(result) = response.result else {
            panic!("expected subscription");
        };
        result
    }

    #[test]
    fn stalled_observer_is_released_and_old_cursor_gets_snapshot() {
        let path = std::env::temp_dir().join(format!("omuvo-projection-{}", new_id().as_str()));
        let mut state = State::new(Store::open(&path).unwrap()).unwrap();
        let session = new_id();
        let summary = fixture_summary(session.clone());
        state.sessions.insert(
            session.clone(),
            Session::new("native".into(), summary, None),
        );
        let (peer, mut events) = state.connect("observer", Access::Observe).unwrap();
        state.subscribe(&peer, new_id(), &session, None).unwrap();
        let Message::Response(Response::Success(response)) = events.try_recv().unwrap() else {
            panic!("expected response")
        };
        let ResponseResult::Subscribe(initial) = response.result else {
            panic!("expected initial snapshot")
        };
        for _ in 0..=QUEUE_CAPACITY {
            let current = state.sessions.get(&session).unwrap();
            let change = Change::SessionUpdated {
                session: current.snapshot.session.clone(),
                revision: current.snapshot.revision.clone(),
            };
            state.commit(&session, vec![change], None);
        }
        assert!(!state.peers.contains_key(&peer));
        let (peer, mut current) = state.connect("observer", Access::Observe).unwrap();
        state
            .subscribe(&peer, new_id(), &session, Some(&initial.cursor))
            .unwrap();
        let Message::Response(Response::Success(response)) = current.try_recv().unwrap() else {
            panic!("expected response")
        };
        let ResponseResult::Subscribe(resumed) = response.result else {
            panic!("expected reset snapshot")
        };
        assert!(matches!(
            resumed.view,
            SubscriptionView::Snapshot {
                reset_reason: Some(ResetReason::CursorExpired),
                ..
            }
        ));
        drop(state);
        std::fs::remove_dir_all(path).unwrap();
    }
}
