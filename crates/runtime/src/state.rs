use std::collections::{HashMap, HashSet, VecDeque};

use hmac::{Hmac, Mac};
use omuvo_protocol::{
    ActivityAttention, ActivityEvent, ActivityEventName, Change, ChangeData, Earlier, ErrorCode,
    ErrorReason, Event, EventKind, EventName, Id, Interaction, Message, Method, ModelOption,
    OperationReceipt, ResetReason, Response, ResponseKind, ResponseResult, Sequence,
    SessionActivity, SessionSnapshot, SessionSubscribeResult, SessionSummary, SubscriptionView,
    SuccessResponse, Timeline, TimelineItem, Turn, TurnStatus, WireError,
};
use sha2::Sha256;
use tokio::sync::mpsc;

use crate::{Access, ConnectionID, Workspace, new_id, public_error, reason, store::Store};

const MAX_CONNECTIONS: usize = 16;
const MAX_SUBSCRIPTIONS: usize = 8;
const MAX_REPLAY: usize = 64;
const MAX_TIMELINE_BYTES: usize = 28_000;
const MAX_TIMELINE_ITEMS: usize = 64;
const MAX_CACHED_SESSIONS: usize = 96;
const MAX_SESSION_SCOPE_OBSERVATIONS: usize = 1024;
pub(crate) const QUEUE_CAPACITY: usize = 96;

pub(crate) type Result<T> = std::result::Result<T, WireError>;

pub(crate) struct Peer {
    pub principal: String,
    pub access: Access,
    pub methods: Option<Vec<Method>>,
    pub inspected_profiles: HashMap<Id, (u64, Vec<ModelOption>)>,
    pub reports_profile_status: bool,
    pub reports_model: bool,
    pub activity: Option<HashMap<Id, SessionActivity>>,
    pub tx: mpsc::Sender<Message>,
    subscriptions: HashMap<Id, Id>,
}

pub(crate) struct State {
    pub store: Store,
    pub sessions: HashMap<Id, Session>,
    pub session_scopes: HashMap<Id, (u64, Option<Workspace>)>,
    pub workbench_withdrawn_sessions: HashSet<Id>,
    pub pending_workbench_withdrawals: HashSet<Id>,
    pub peers: HashMap<ConnectionID, Peer>,
    pub unavailable_profiles: Vec<omuvo_agent_core::Profile>,
    pub pages: VecDeque<Page>,
    pub creating: usize,
    workspace: Workspace,
    history_request: u64,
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
    pub history_out_of_scope: bool,
    pub history_observed_at: u64,
    pub history_scope_seen_at: u64,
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
    timeline_item_bytes: Vec<usize>,
    timeline_bytes: usize,
}

pub(crate) struct ActiveTurn {
    pub id: Id,
    pub supersedes: Option<Id>,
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
    fn projection(&self) -> u8 {
        u8::from(self.can_query_operations()) | (u8::from(self.reports_model) << 1)
    }

    fn can_query_operations(&self) -> bool {
        self.methods
            .as_ref()
            .is_some_and(|methods| methods.contains(&Method::OperationGet))
    }
}

impl State {
    pub fn new(store: Store, workspace: Workspace) -> rusqlite::Result<Self> {
        let cursor_key = store.cursor_key()?;
        let workbench_withdrawn_sessions =
            store.workbench_withdrawn_sessions(&workspace.identity())?;
        Ok(Self {
            cursor_key,
            store,
            sessions: HashMap::new(),
            session_scopes: HashMap::new(),
            workbench_withdrawn_sessions,
            pending_workbench_withdrawals: HashSet::new(),
            peers: HashMap::new(),
            unavailable_profiles: Vec::new(),
            pages: VecDeque::new(),
            creating: 0,
            workspace,
            history_request: 0,
        })
    }

    pub fn observe_scope(
        &mut self,
        session: &Id,
        observed_at: u64,
        workspace: Option<Workspace>,
    ) -> bool {
        if self
            .sessions
            .get(session)
            .is_some_and(|cached| cached.history_scope_seen_at > observed_at)
        {
            return false;
        }
        if let Some((current, scope)) = self.session_scopes.get_mut(session) {
            if *current > observed_at {
                return false;
            }
            *current = observed_at;
            *scope = workspace;
            return true;
        }
        if self.session_scopes.len() >= MAX_SESSION_SCOPE_OBSERVATIONS
            && let Some((oldest, (age, _))) =
                self.session_scopes.iter().min_by_key(|(_, (age, _))| *age)
        {
            if *age > observed_at {
                return false;
            }
            let oldest = oldest.clone();
            self.session_scopes.remove(&oldest);
        }
        self.session_scopes
            .insert(session.clone(), (observed_at, workspace));
        true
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
                inspected_profiles: HashMap::new(),
                reports_profile_status: false,
                reports_model: false,
                activity: None,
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
        self.remove_session(&victim);
        Ok(())
    }

    pub fn insert_session(&mut self, id: Id, session: Session) {
        self.sessions.insert(id.clone(), session);
        self.publish_activity(&id);
    }

    pub fn remove_session(&mut self, id: &Id) {
        if self.sessions.remove(id).is_some() {
            self.publish_activity(id);
        }
    }

    pub fn activity_snapshot(&self) -> Vec<SessionActivity> {
        if self.workspace.verify().is_err() {
            return Vec::new();
        }
        let mut entries: Vec<_> = self
            .sessions
            .values()
            .filter_map(|session| self.visible_activity_verified(session))
            .collect();
        entries.sort_unstable_by(|left, right| {
            left.session_id.as_str().cmp(right.session_id.as_str())
        });
        entries
    }

    pub fn next_history_request(&mut self) -> u64 {
        self.history_request += 1;
        self.history_request
    }

    fn visible_activity_verified(&self, session: &Session) -> Option<SessionActivity> {
        if session.history_out_of_scope {
            return None;
        }
        let activity = session.activity()?;
        self.workspace
            .contains_verified(session.workspace.as_ref()?)
            .then_some(activity)
    }

    fn visible_activity(&self, session: &Session) -> Option<SessionActivity> {
        if session.history_out_of_scope {
            return None;
        }
        let activity = session.activity()?;
        self.workspace
            .contains(session.workspace.as_ref()?)
            .then_some(activity)
    }

    pub fn publish_activity(&mut self, id: &Id) {
        if !self.peers.values().any(|peer| peer.activity.is_some()) {
            return;
        }
        let activity = self
            .sessions
            .get(id)
            .and_then(|session| self.visible_activity(session));
        self.peers.retain(|_, peer| {
            let Some(entries) = &mut peer.activity else {
                return true;
            };
            if entries.get(id) == activity.as_ref() {
                return true;
            }
            let data = if let Some(entry) = &activity {
                entries.insert(id.clone(), entry.clone());
                entry.clone()
            } else {
                entries.remove(id);
                SessionActivity {
                    session_id: id.clone(),
                    turn_id: None,
                    status: None,
                    attention: None,
                }
            };
            peer.tx
                .try_send(Message::Activity(ActivityEvent {
                    kind: EventKind::Event,
                    event: ActivityEventName::SessionActivity,
                    data,
                }))
                .is_ok()
        });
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
            .filter(|session| !session.history_out_of_scope)
            .ok_or_else(|| reason(ErrorReason::SessionMissing))?;
        if session.fresh && session.lease_releasing {
            return Err(reason(ErrorReason::SessionBusy));
        }
        let subscription = new_id();
        let mut sequence = session.seq;
        let mut reset = None;
        let mut replay = Vec::new();
        if let Some((epoch, offset, projection)) = parsed {
            if epoch != session.epoch.as_str() {
                reset = Some(ResetReason::EpochChanged);
            } else if offset > session.seq {
                return Err(reason(ErrorReason::InvalidCursor));
            } else if projection != Some(peer.projection()) {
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
            let mut snapshot = session.snapshot.clone();
            if !peer.reports_model {
                snapshot.session.configured_model = None;
                if let Some(turn) = &mut snapshot.turn {
                    turn.reported_model = None;
                }
            }
            SubscriptionView::Snapshot {
                snapshot: Box::new(snapshot),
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
        let activity_changed = changes.iter().any(|change| {
            matches!(
                change,
                Change::SessionUpdated { .. }
                    | Change::TurnSet { .. }
                    | Change::InteractionOpened { .. }
                    | Change::InteractionClosed { .. }
            )
        });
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
        if activity_changed {
            self.publish_activity(session_id);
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
        if !peer.reports_model {
            for change in &mut changes {
                match change {
                    Change::TurnSet { turn, .. } => turn.reported_model = None,
                    Change::SessionUpdated { session, .. } => session.configured_model = None,
                    _ => {}
                }
            }
        }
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
        let view = peer.projection();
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
    ) -> Result<(&'a str, u64, Option<u8>)> {
        let invalid = || reason(ErrorReason::InvalidCursor);
        let (payload, signature) = cursor.as_str().rsplit_once('.').ok_or_else(invalid)?;
        let (epoch, offset) = payload.split_once('.').ok_or_else(invalid)?;
        let bytes: [u8; 32] = parse_signature(signature).ok_or_else(invalid)?;
        let mut mac = self.mac(principal, session);
        mac.update(payload.as_bytes());
        mac.verify_slice(&bytes).map_err(|_| invalid())?;
        let (sequence, projection) = match offset.split_once('.') {
            None => (offset, None),
            Some((sequence, view @ ("0" | "1" | "2" | "3"))) => {
                (sequence, Some(view.as_bytes()[0] - b'0'))
            }
            Some(_) => return Err(invalid()),
        };
        let seq = sequence.parse::<u64>().map_err(|_| invalid())?;
        Ok((epoch, seq, projection))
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
    pub fn history_anchor(&self) -> (Id, u64) {
        (self.epoch.clone(), self.generation)
    }

    pub fn matches_history_anchor(&self, anchor: &(Id, u64)) -> bool {
        self.epoch == anchor.0 && self.generation == anchor.1
    }

    pub fn matches_history_request(&self, anchor: &(Id, u64), request: u64) -> bool {
        self.matches_history_anchor(anchor) && request > self.history_observed_at
    }

    fn activity(&self) -> Option<SessionActivity> {
        let turn = self.snapshot.turn.as_ref()?;
        let mut attention = None;
        if matches!(
            turn.status,
            TurnStatus::Starting | TurnStatus::Running | TurnStatus::Stopping
        ) && self
            .active
            .as_ref()
            .is_some_and(|active| active.id == turn.turn_id)
        {
            for interaction in &self.snapshot.interactions {
                match interaction {
                    Interaction::Approval { turn_id, .. } if *turn_id == turn.turn_id => {
                        attention = Some(ActivityAttention::Approval);
                        break;
                    }
                    Interaction::Input { turn_id, .. } if *turn_id == turn.turn_id => {
                        attention = Some(ActivityAttention::Input);
                    }
                    _ => {}
                }
            }
        }
        Some(SessionActivity {
            session_id: self.snapshot.session.session_id.clone(),
            turn_id: Some(turn.turn_id.clone()),
            status: Some(turn.status),
            attention,
        })
    }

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
            history_out_of_scope: false,
            history_observed_at: 0,
            history_scope_seen_at: 0,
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
            timeline_item_bytes: Vec::new(),
            timeline_bytes: 2,
        }
    }

    pub fn adopt_timeline(&mut self, incoming: &mut Self) {
        self.snapshot.timeline = std::mem::replace(
            &mut incoming.snapshot.timeline,
            Timeline {
                items: Vec::new(),
                earlier: Earlier::Unknown,
            },
        );
        self.timeline_item_bytes = std::mem::take(&mut incoming.timeline_item_bytes);
        self.timeline_bytes = std::mem::replace(&mut incoming.timeline_bytes, 2);
    }

    pub fn mark_history_reset(&mut self) {
        self.history_reset_at = Some(self.seq + 1);
    }

    pub fn set_turn(&mut self, mut turn: Turn) -> Change {
        if turn.reported_model.is_none()
            && let Some(current) = self
                .snapshot
                .turn
                .as_ref()
                .filter(|current| current.turn_id == turn.turn_id)
        {
            turn.reported_model.clone_from(&current.reported_model);
        }
        self.snapshot.turn = Some(turn.clone());
        self.snapshot.revision = new_id();
        Change::TurnSet {
            turn,
            revision: self.snapshot.revision.clone(),
        }
    }

    pub fn upsert(&mut self, item: TimelineItem) -> Change {
        let new_bytes = serde_json::to_vec(&item).map_or(usize::MAX, |value| value.len());
        if let Some(index) = self
            .snapshot
            .timeline
            .items
            .iter()
            .position(|previous| item_id(previous) == item_id(&item))
        {
            self.snapshot.timeline.items[index] = item.clone();
            let old_bytes = self.timeline_item_bytes[index];
            self.timeline_item_bytes[index] = new_bytes;
            self.timeline_bytes = if new_bytes == usize::MAX || self.timeline_bytes == usize::MAX {
                usize::MAX
            } else {
                self.timeline_bytes
                    .saturating_sub(old_bytes)
                    .saturating_add(new_bytes)
            };
        } else {
            let separator = usize::from(!self.snapshot.timeline.items.is_empty());
            self.snapshot.timeline.items.push(item.clone());
            self.timeline_item_bytes.push(new_bytes);
            self.timeline_bytes = if new_bytes == usize::MAX || self.timeline_bytes == usize::MAX {
                usize::MAX
            } else {
                self.timeline_bytes
                    .saturating_add(separator)
                    .saturating_add(new_bytes)
            };
        }
        Change::ItemUpserted { item }
    }

    pub fn append_item_delta(&mut self, turn: &Id, id: Id, delta: &str) -> Option<Change> {
        let index = self
            .snapshot
            .timeline
            .items
            .iter()
            .position(|item| item_id(item) == &id)?;
        let (text, truncated) = match &mut self.snapshot.timeline.items[index] {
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
        let end = delta.floor_char_boundary(4096usize.saturating_sub(text.len()).min(delta.len()));
        let additional = &delta[..end];
        let became_truncated = !*truncated && additional.len() < delta.len();
        *truncated |= became_truncated;
        if additional.is_empty() && !became_truncated {
            return None;
        }
        text.push_str(additional);
        let added = json_escaped_len(additional);
        let shrink = usize::from(became_truncated);
        if self.timeline_item_bytes[index] != usize::MAX {
            self.timeline_item_bytes[index] = self.timeline_item_bytes[index]
                .saturating_add(added)
                .saturating_sub(shrink);
        }
        if self.timeline_bytes != usize::MAX {
            self.timeline_bytes = self
                .timeline_bytes
                .saturating_add(added)
                .saturating_sub(shrink);
        }
        Some(Change::ItemTextAppended {
            item_id: id,
            text: additional.into(),
            truncated: *truncated,
        })
    }

    pub fn settle_text(&mut self, turn_id: &Id, status: omuvo_protocol::TextStatus) -> Vec<Change> {
        let mut changes = Vec::new();
        for (index, item) in self.snapshot.timeline.items.iter_mut().enumerate() {
            let TimelineItem::Assistant {
                turn_id: owner,
                status: current,
                ..
            } = item
            else {
                continue;
            };
            if owner != turn_id
                || !matches!(
                    *current,
                    omuvo_protocol::TextStatus::Streaming | omuvo_protocol::TextStatus::Unknown
                )
                || *current == status
            {
                continue;
            }
            let old_len = json_status_len(*current);
            let new_len = json_status_len(status);
            *current = status;
            if self.timeline_item_bytes[index] != usize::MAX {
                self.timeline_item_bytes[index] = self.timeline_item_bytes[index]
                    .saturating_sub(old_len)
                    .saturating_add(new_len);
            }
            if self.timeline_bytes != usize::MAX {
                self.timeline_bytes = self
                    .timeline_bytes
                    .saturating_sub(old_len)
                    .saturating_add(new_len);
            }
            changes.push(Change::ItemUpserted { item: item.clone() });
        }
        changes
    }

    pub fn trim(&mut self) -> Option<Change> {
        debug_assert_eq!(
            self.timeline_bytes,
            serde_json::to_vec(&self.snapshot.timeline.items)
                .map_or(usize::MAX, |value| value.len())
        );
        let timeline = &mut self.snapshot.timeline;
        let mut item_ids = Vec::new();
        while !timeline.items.is_empty()
            && (timeline.items.len() > MAX_TIMELINE_ITEMS
                || self.timeline_bytes > MAX_TIMELINE_BYTES)
        {
            let first = timeline.items.remove(0);
            let first_bytes = self.timeline_item_bytes.remove(0);
            if self.timeline_bytes != usize::MAX && first_bytes != usize::MAX {
                let separator = usize::from(!timeline.items.is_empty());
                self.timeline_bytes = self
                    .timeline_bytes
                    .saturating_sub(first_bytes)
                    .saturating_sub(separator);
            }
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

fn json_status_len(status: omuvo_protocol::TextStatus) -> usize {
    use omuvo_protocol::TextStatus;
    match status {
        TextStatus::Streaming => "streaming".len(),
        TextStatus::Completed => "completed".len(),
        TextStatus::Cancelled => "cancelled".len(),
        TextStatus::Failed => "failed".len(),
        TextStatus::Unknown => "unknown".len(),
    }
}

fn json_escaped_len(value: &str) -> usize {
    let mut len = 0;
    for byte in value.bytes() {
        len += match byte {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    len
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
            configured_model: None,
        }
    }

    #[test]
    fn activity_respects_workspace_scope_removes_entries_and_disconnects_on_overflow() {
        let path = std::env::temp_dir().join(format!("omuvo-activity-{}", new_id().as_str()));
        let store = Store::open(&path).unwrap();
        let workspace_path = path.join("workspace");
        std::fs::create_dir(&workspace_path).unwrap();
        let workspace = Workspace::pin(&workspace_path).unwrap();
        let mut state = State::new(store, workspace.clone()).unwrap();
        let (observer, mut messages) = state.connect("observer", Access::Observe).unwrap();
        state.peers.get_mut(&observer).unwrap().activity = Some(HashMap::new());
        let (legacy, mut legacy_messages) = state.connect("legacy", Access::Observe).unwrap();
        let make_session = |workspace| {
            let id = new_id();
            let mut session = Session::new("native".into(), fixture_summary(id.clone()), workspace);
            session.set_turn(Turn {
                turn_id: new_id(),
                status: TurnStatus::Completed,
                failure_code: None,
                reported_model: None,
            });
            (id, session)
        };
        let (outside, session) = make_session(Workspace::pin(&path));
        state.insert_session(outside.clone(), session);
        assert!(messages.try_recv().is_err());
        assert!(state.activity_snapshot().is_empty());

        let (id, session) = make_session(Some(workspace.clone()));
        state.insert_session(id.clone(), session);
        let Message::Activity(event) = messages.try_recv().unwrap() else {
            panic!("expected visible session activity");
        };
        assert_eq!(event.data.session_id, id);
        assert_eq!(state.activity_snapshot(), vec![event.data]);
        state.commit(
            &id,
            vec![Change::ItemTextAppended {
                item_id: new_id(),
                text: "private".into(),
                truncated: false,
            }],
            None,
        );
        assert!(messages.try_recv().is_err());
        state.remove_session(&id);
        let Message::Activity(event) = messages.try_recv().unwrap() else {
            panic!("expected activity removal");
        };
        assert_eq!(event.data.session_id, id);
        assert_eq!(event.data.status, None);
        assert_eq!(event.data.turn_id, None);
        assert!(state.activity_snapshot().is_empty());

        let (id, session) = make_session(Some(workspace));
        state.insert_session(id.clone(), session);
        for _ in 0..QUEUE_CAPACITY {
            let change = state.sessions.get_mut(&id).unwrap().set_turn(Turn {
                turn_id: new_id(),
                status: TurnStatus::Running,
                failure_code: None,
                reported_model: None,
            });
            state.commit(&id, vec![change], None);
        }
        assert!(!state.peers.contains_key(&observer));
        assert!(state.peers.contains_key(&legacy));
        assert_eq!(messages.len(), QUEUE_CAPACITY);
        assert!(messages.is_closed());
        assert!(legacy_messages.try_recv().is_err());
        drop(state);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn model_projection_is_opt_in_for_snapshots_events_and_resume() {
        let path = std::env::temp_dir().join(format!("omuvo-model-{}", new_id().as_str()));
        let store = Store::open(&path).unwrap();
        let mut state = State::new(store, Workspace::pin(&path).unwrap()).unwrap();
        let id = new_id();
        let mut summary = fixture_summary(id.clone());
        summary.configured_model = Some(Id::new("base").unwrap());
        let mut session = Session::new("native".into(), summary.clone(), None);
        let turn = Turn {
            turn_id: new_id(),
            status: TurnStatus::Running,
            reported_model: Some(Id::new("routed").unwrap()),
            failure_code: None,
        };
        let change = session.set_turn(turn.clone());
        state.sessions.insert(id.clone(), session);
        let (legacy, mut old_events) = state.connect("owner", Access::Observe).unwrap();
        let (client, mut events) = state.connect("owner", Access::Observe).unwrap();
        state.peers.get_mut(&client).unwrap().reports_model = true;
        state.subscribe(&legacy, new_id(), &id, None).unwrap();
        let initial = subscription_result(&mut old_events);
        let SubscriptionView::Snapshot { snapshot, .. } = initial.view else {
            panic!("expected a legacy snapshot");
        };
        assert_eq!(snapshot.session.configured_model, None);
        assert_eq!(snapshot.turn.unwrap().reported_model, None);
        state
            .subscribe(&client, new_id(), &id, Some(&initial.cursor))
            .unwrap();
        let SubscriptionView::Snapshot {
            snapshot,
            reset_reason,
        } = subscription_result(&mut events).view
        else {
            panic!("expected a model-aware snapshot");
        };
        assert_eq!(reset_reason, Some(ResetReason::ViewChanged));
        assert_eq!(snapshot.session.configured_model, summary.configured_model);
        assert_eq!(snapshot.turn, Some(turn));
        state.commit(
            &id,
            vec![
                Change::SessionUpdated {
                    session: summary,
                    revision: new_id(),
                },
                change,
            ],
            None,
        );
        for (queue, visible) in [(&mut old_events, false), (&mut events, true)] {
            let Message::Event(event) = queue.try_recv().unwrap() else {
                panic!("expected a delta");
            };
            let [
                Change::SessionUpdated { session, .. },
                Change::TurnSet { turn, .. },
            ] = &event.data.changes[..]
            else {
                panic!("expected model changes");
            };
            assert_eq!(session.configured_model.is_some(), visible);
            assert_eq!(turn.reported_model.is_some(), visible);
        }
        drop(state);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn changed_operation_visibility_resets_a_valid_cursor() {
        let path = std::env::temp_dir().join(format!("omuvo-projection-{}", new_id().as_str()));
        let store = Store::open(&path).unwrap();
        let mut state = State::new(store, Workspace::pin(&path).unwrap()).unwrap();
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
        let store = Store::open(&path).unwrap();
        let mut state = State::new(store, Workspace::pin(&path).unwrap()).unwrap();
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

    #[test]
    fn incremental_timeline_bytes_match_json_serialization() {
        let id = new_id();
        let turn_id = new_id();
        let mut session = Session::new("native".into(), fixture_summary(id), None);
        let check = |session: &Session| {
            assert_eq!(
                session.timeline_bytes,
                serde_json::to_vec(&session.snapshot.timeline.items)
                    .unwrap()
                    .len()
            );
        };
        check(&session);
        let item_a = new_id();
        session.upsert(TimelineItem::Assistant {
            item_id: item_a.clone(),
            turn_id: turn_id.clone(),
            text: "hi".into(),
            status: omuvo_protocol::TextStatus::Streaming,
            truncated: false,
        });
        check(&session);
        session.append_item_delta(&turn_id, item_a.clone(), " \"quote\" \\\n\t\x01你好");
        check(&session);
        let big = "a".repeat(5000);
        session.append_item_delta(&turn_id, item_a.clone(), &big);
        check(&session);
        session.settle_text(&turn_id, omuvo_protocol::TextStatus::Completed);
        check(&session);
        let item_b = new_id();
        session.upsert(TimelineItem::User {
            item_id: item_b,
            turn_id: turn_id.clone(),
            text: "next".into(),
            status: omuvo_protocol::TextStatus::Completed,
            truncated: false,
        });
        check(&session);
        session.upsert(TimelineItem::Assistant {
            item_id: item_a,
            turn_id,
            text: "replaced".into(),
            status: omuvo_protocol::TextStatus::Failed,
            truncated: false,
        });
        check(&session);
        for _ in 0..8 {
            session.upsert(TimelineItem::Assistant {
                item_id: new_id(),
                turn_id: new_id(),
                text: "x".repeat(4000),
                status: omuvo_protocol::TextStatus::Completed,
                truncated: false,
            });
            check(&session);
        }
        assert!(session.trim().is_some());
        check(&session);
    }
}
