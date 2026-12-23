use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    future::pending,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use omuvo_agent_core::{
    Event, InteractionHandle, InteractionResolution, TimelineUpdate, TurnIdentity,
};
use omuvo_protocol::{ApprovalDecision, Id, Interaction, TurnStatus};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout_at},
};

use crate::{
    InteractionResponse, events, native_id, project_interaction, projection::valid_answers,
    turn_status,
};

#[cfg(test)]
mod tests;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_ISOLATABLE_FRAME_BYTES: usize = 32 * 1024 * 1024;
const QUEUE_CAPACITY: usize = 64;
const EARLY_EVENT_BYTES: usize = 128 * 1024;
const MAX_SERVER_REQUEST_IDS: usize = 4096;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum RequestId {
    Number(i64),
    Text(String),
}

impl RequestId {
    fn parse(value: &Value) -> Option<Self> {
        if let Some(number) = value.as_i64() {
            return Some(Self::Number(number));
        }
        value
            .as_str()
            .filter(|text| text.len() <= 1024)
            .map(|text| Self::Text(text.to_owned()))
    }

    fn to_value(&self) -> Value {
        match self {
            Self::Number(number) => json!(number),
            Self::Text(text) => json!(text),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Error {
    SpawnFailed,
    Unavailable,
    Busy,
    InvalidRequest,
    HistoryTooLarge,
    NativeRejected { code: i64 },
    OutcomeUnknown,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SpawnFailed => formatter.write_str("could not start Codex app-server"),
            Self::Unavailable => formatter.write_str("Codex app-server is unavailable"),
            Self::Busy => formatter.write_str("Codex app-server request queue is full"),
            Self::InvalidRequest => formatter.write_str("invalid Codex adapter request"),
            Self::HistoryTooLarge => formatter.write_str("Codex history exceeds the frame limit"),
            Self::NativeRejected { code } => {
                write!(formatter, "Codex rejected the request ({code})")
            }
            Self::OutcomeUnknown => formatter.write_str("Codex request outcome is unknown"),
        }
    }
}

impl std::error::Error for Error {}

type Reply = oneshot::Sender<Result<Value, Error>>;

struct Frame {
    action: Action,
    deadline: Instant,
    reply: Reply,
}

enum Action {
    Send(Value),
    Request {
        id: u64,
        method: &'static str,
        params: Value,
        start: Option<PendingStart>,
    },
    Respond {
        handle: InteractionHandle,
        response: InteractionResponse,
    },
}

#[derive(Clone)]
pub(crate) struct Transport {
    frames: mpsc::Sender<Frame>,
    next_id: Arc<AtomicU64>,
    timeout: Duration,
}

impl Transport {
    pub(crate) fn spawn(
        mut command: Command,
        timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Error::SpawnFailed)?;
        let stdin = child.stdin.take().ok_or(Error::SpawnFailed)?;
        let stdout = child.stdout.take().ok_or(Error::SpawnFailed)?;
        let (frames, frame_receiver) = mpsc::channel(QUEUE_CAPACITY);
        let (event_sender, events) = mpsc::channel(QUEUE_CAPACITY);

        tokio::spawn(async move {
            supervise(
                stdin,
                BufReader::new(stdout),
                frame_receiver,
                event_sender.clone(),
                timeout,
            )
            .await;
            let _ = child.kill().await;
            drop(event_sender);
        });

        Ok((
            Self {
                frames,
                next_id: Arc::new(AtomicU64::new(1)),
                timeout,
            },
            events,
        ))
    }

    pub(crate) async fn send(&self, message: Value) -> Result<(), Error> {
        self.dispatch(Action::Send(message)).await.map(|_| ())
    }

    pub(crate) async fn request(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<Value, Error> {
        self.request_with_start(method, params, None).await
    }

    pub(crate) async fn request_start(
        &self,
        method: &'static str,
        params: Value,
        session_id: &str,
        public_turn: &Id,
    ) -> Result<Value, Error> {
        self.request_with_start(
            method,
            params,
            Some(PendingStart {
                session_id: session_id.into(),
                public_turn: public_turn.clone(),
                early_events: Vec::new(),
                early_bytes: 0,
            }),
        )
        .await
    }

    async fn request_with_start(
        &self,
        method: &'static str,
        params: Value,
        start: Option<PendingStart>,
    ) -> Result<Value, Error> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.dispatch(Action::Request {
            id,
            method,
            params,
            start,
        })
        .await
    }

    pub(crate) async fn respond(
        &self,
        handle: &InteractionHandle,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        self.dispatch(Action::Respond {
            handle: handle.clone(),
            response,
        })
        .await
        .map(|_| ())
    }

    async fn dispatch(&self, action: Action) -> Result<Value, Error> {
        let deadline = Instant::now() + self.timeout;
        let (reply, received) = oneshot::channel();
        self.frames
            .try_send(Frame {
                action,
                deadline,
                reply,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => Error::Busy,
                mpsc::error::TrySendError::Closed(_) => Error::Unavailable,
            })?;
        timeout_at(deadline, received)
            .await
            .map_err(|_| Error::OutcomeUnknown)?
            .map_err(|_| Error::OutcomeUnknown)?
    }
}

struct PendingInteraction {
    handle: InteractionHandle,
    intent: Interaction,
    thread_id: String,
    dispatched: bool,
    decision_written: bool,
}

struct PendingStart {
    session_id: String,
    public_turn: Id,
    early_events: Vec<Event>,
    early_bytes: usize,
}

#[derive(Default)]
struct State {
    replies: HashMap<u64, Reply>,
    history_reads: VecDeque<u64>,
    interactions: HashMap<RequestId, PendingInteraction>,
    seen_server_requests: HashSet<RequestId>,
    starts: HashMap<u64, (Instant, PendingStart)>,
    uncertain_starts: HashMap<String, Instant>,
    next_interaction: u64,
}

impl State {
    fn interaction(&self, handle: &InteractionHandle) -> Option<(&RequestId, &PendingInteraction)> {
        self.interactions
            .iter()
            .find(|(_, request)| &request.handle == handle)
    }
}

async fn supervise(
    mut output: impl AsyncWrite + Unpin,
    mut input: impl AsyncBufRead + Unpin,
    mut frames: mpsc::Receiver<Frame>,
    events: mpsc::Sender<Event>,
    timeout: Duration,
) {
    let mut state = State::default();
    let mut line = Vec::new();
    let mut queued = VecDeque::new();
    let mut drain_deadline = None;
    loop {
        let next_expiration = state.starts.values().map(|(deadline, _)| *deadline).min();
        let result = tokio::select! {
            frame = frames.recv() => {
                let Some(frame) = frame else { break };
                write_frame(&mut output, frame, &mut state).await
            }
            message = read_frame(&mut input, &mut line), if queued.is_empty() => {
                let Ok(message) = message else { break };
                match message {
                    Incoming::Message(message) => {
                        receive(&mut output, &mut queued, &mut state, message, timeout).await
                    }
                    Incoming::OversizedHistory(id) => reject_oversized_history(&mut state, id),
                }
            }
            permit = events.reserve(), if !queued.is_empty() => {
                let Ok(permit) = permit else { break };
                let Some(event) = queued.pop_front() else { break };
                permit.send(event);
                drain_deadline = None;
                Ok(())
            }
            _ = wait_for_expiration(next_expiration) => {
                expire_starts(&mut output, &mut queued, &mut state, timeout).await
            }
            _ = wait_for_expiration(drain_deadline) => break,
            _ = events.closed() => break,
        };
        if result.is_err() {
            break;
        }
        if !queued.is_empty() {
            drain_deadline.get_or_insert_with(|| Instant::now() + timeout);
        }
    }
}

async fn wait_for_expiration(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}

async fn expire_starts(
    output: &mut (impl AsyncWrite + Unpin),
    events: &mut VecDeque<Event>,
    state: &mut State,
    timeout: Duration,
) -> Result<(), ()> {
    let now = Instant::now();
    let expired: Vec<_> = state
        .starts
        .iter()
        .filter(|(_, (deadline, _))| *deadline <= now)
        .map(|(id, _)| *id)
        .collect();
    for id in expired {
        if let Some(reply) = state.replies.remove(&id) {
            let _ = reply.send(Err(Error::OutcomeUnknown));
        }
        if let Some((_, start)) = state.starts.remove(&id) {
            finish_start(output, events, state, start, None, timeout).await?;
        }
    }
    Ok(())
}

enum Incoming {
    Message(Value),
    OversizedHistory(u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryEnvelope<'a> {
    id: u64,
    result: &'a RawValue,
    jsonrpc: Option<&'a str>,
}

async fn read_frame(
    input: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> Result<Incoming, ()> {
    loop {
        let chunk = input.fill_buf().await.map_err(|_| ())?;
        if chunk.is_empty() {
            return Err(());
        }
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let len = end.map_or(chunk.len(), |index| index + 1);
        if line.len() + len > MAX_ISOLATABLE_FRAME_BYTES {
            return Err(());
        }
        line.extend_from_slice(&chunk[..len]);
        input.consume(len);
        if end.is_some() {
            if line.len() <= MAX_FRAME_BYTES {
                let parsed = serde_json::from_slice(line).map_err(|_| ());
                line.clear();
                return parsed.map(Incoming::Message);
            }
            let parsed = oversized_history(line);
            *line = Vec::new();
            return parsed.map(Incoming::OversizedHistory);
        }
    }
}

fn oversized_history(line: &[u8]) -> Result<u64, ()> {
    let text = std::str::from_utf8(line).map_err(|_| ())?;
    let envelope: HistoryEnvelope<'_> = serde_json::from_str(text).map_err(|_| ())?;
    if envelope.jsonrpc.is_some_and(|version| version != "2.0")
        || !envelope.result.get().starts_with('{')
    {
        return Err(());
    }
    Ok(envelope.id)
}

fn reject_oversized_history(state: &mut State, id: u64) -> Result<(), ()> {
    let position = state
        .history_reads
        .iter()
        .position(|read| *read == id)
        .ok_or(())?;
    state.history_reads.remove(position);
    if let Some(reply) = state.replies.remove(&id) {
        let _ = reply.send(Err(Error::HistoryTooLarge));
    }
    Ok(())
}

async fn write_frame(
    output: &mut (impl AsyncWrite + Unpin),
    frame: Frame,
    state: &mut State,
) -> Result<(), ()> {
    let Frame {
        action,
        deadline,
        reply,
    } = frame;
    if reply.is_closed() || Instant::now() >= deadline {
        return Ok(());
    }
    let mut pending_start = None;
    let (message, request_id, interaction_dispatch) = match action {
        Action::Send(message) => (message, None, None),
        Action::Request {
            id,
            method,
            params,
            start,
        } => {
            state.replies.retain(|_, waiting| !waiting.is_closed());
            if state.replies.len() >= QUEUE_CAPACITY
                || start.as_ref().is_some_and(|request| {
                    state.starts.len() >= QUEUE_CAPACITY
                        || state
                            .starts
                            .values()
                            .any(|(_, active)| active.session_id == request.session_id)
                })
            {
                let _ = reply.send(Err(Error::Busy));
                return Ok(());
            }
            if let Some(request) = start.as_ref() {
                state.uncertain_starts.remove(&request.session_id);
            }
            pending_start = start;
            (
                json!({ "id": id, "method": method, "params": params }),
                Some((id, method == "thread/read")),
                None,
            )
        }
        Action::Respond { handle, response } => {
            let decision = !matches!(&response, InteractionResponse::Reject);
            let Some((id, pending)) = state.interaction(&handle) else {
                let _ = reply.send(Err(Error::InvalidRequest));
                return Ok(());
            };
            let Some(message) = interaction_reply(id, Some(pending), response) else {
                let _ = reply.send(Err(Error::InvalidRequest));
                return Ok(());
            };
            (message, None, Some((id.clone(), decision)))
        }
    };

    if !write_message(output, &message, deadline).await? {
        let _ = reply.send(Err(Error::InvalidRequest));
        return Ok(());
    }
    if let Some((id, is_history_read)) = request_id {
        if is_history_read {
            if state.history_reads.len() >= 2 * QUEUE_CAPACITY {
                let Some(index) = state
                    .history_reads
                    .iter()
                    .position(|read| !state.replies.contains_key(read))
                else {
                    return Err(());
                };
                state.history_reads.remove(index);
            }
            state.history_reads.push_back(id);
        }
        state.replies.insert(id, reply);
        if let Some(start) = pending_start {
            state.starts.insert(id, (deadline, start));
        }
    } else {
        if let Some((id, decision)) = interaction_dispatch
            && let Some(interaction) = state.interactions.get_mut(&id)
        {
            interaction.dispatched = true;
            interaction.decision_written = decision;
        }
        let _ = reply.send(Ok(Value::Null));
    }
    Ok(())
}

fn interaction_reply(
    id: &RequestId,
    pending: Option<&PendingInteraction>,
    response: InteractionResponse,
) -> Option<Value> {
    let pending = pending.filter(|pending| !pending.dispatched)?;
    let result = match (&pending.intent, response) {
        (
            Interaction::Approval {
                allowed_decisions, ..
            },
            InteractionResponse::Approve,
        ) if allowed_decisions.contains(&ApprovalDecision::AcceptOnce) => {
            json!({ "decision": "accept" })
        }
        (
            Interaction::Approval {
                allowed_decisions, ..
            },
            InteractionResponse::Deny,
        ) if allowed_decisions.contains(&ApprovalDecision::Decline) => {
            json!({ "decision": "decline" })
        }
        (
            Interaction::Approval {
                allowed_decisions, ..
            },
            InteractionResponse::Cancel,
        ) if allowed_decisions.contains(&ApprovalDecision::Cancel) => {
            json!({ "decision": "cancel" })
        }
        (Interaction::Input { questions, .. }, InteractionResponse::Answers(answers))
            if valid_answers(questions, &answers) =>
        {
            json!({
                "answers": answers.into_iter()
                    .map(|(id, answers)| (id, json!({ "answers": answers })))
                    .collect::<serde_json::Map<String, Value>>()
            })
        }
        (_, InteractionResponse::Reject) => {
            return Some(json!({
                "id": id.to_value(),
                "error": { "code": -32601, "message": "Unsupported Codex server request" }
            }));
        }
        _ => return None,
    };
    Some(json!({ "id": id.to_value(), "result": result }))
}

async fn write_message(
    output: &mut (impl AsyncWrite + Unpin),
    message: &Value,
    deadline: Instant,
) -> Result<bool, ()> {
    let mut bytes = serde_json::to_vec(message).map_err(|_| ())?;
    if bytes.len() >= MAX_FRAME_BYTES {
        return Ok(false);
    }
    bytes.push(b'\n');
    timeout_at(deadline, async {
        output.write_all(&bytes).await?;
        output.flush().await
    })
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    Ok(true)
}

async fn receive(
    output: &mut (impl AsyncWrite + Unpin),
    events: &mut VecDeque<Event>,
    state: &mut State,
    message: Value,
    timeout: Duration,
) -> Result<(), ()> {
    let mut message = match message {
        Value::Object(map) => map,
        _ => return Err(()),
    };
    let id = message.remove("id");
    let method = message.remove("method");
    let params = message.remove("params").unwrap_or(Value::Null);

    match (id, method) {
        (Some(id), None) => {
            if let Some(id) = id.as_u64()
                && let Some(index) = state.history_reads.iter().position(|read| *read == id)
            {
                state.history_reads.remove(index);
            }
            if let Some(id) = id.as_u64()
                && let Some(reply) = state.replies.remove(&id)
            {
                let mut result = match (message.remove("result"), message.remove("error")) {
                    (Some(result), None) => Ok(result),
                    (None, Some(error)) => error
                        .get("code")
                        .and_then(Value::as_i64)
                        .map_or(Err(Error::OutcomeUnknown), |code| {
                            Err(Error::NativeRejected { code })
                        }),
                    _ => Err(Error::OutcomeUnknown),
                };
                if let Some((deadline, start)) = state.starts.remove(&id) {
                    let now = Instant::now();
                    if now >= deadline {
                        result = Err(Error::OutcomeUnknown);
                    } else if result == Err(Error::OutcomeUnknown)
                        || result
                            .as_ref()
                            .is_ok_and(|value| native_id(&value["turn"], "id").is_none())
                    {
                        state.uncertain_starts.retain(|_, expires| *expires > now);
                        if state.uncertain_starts.len() < QUEUE_CAPACITY {
                            state
                                .uncertain_starts
                                .insert(start.session_id.clone(), deadline);
                        }
                        result = Err(Error::OutcomeUnknown);
                    }
                    finish_start(output, events, state, start, result.as_ref().ok(), timeout)
                        .await?;
                }
                let _ = reply.send(result);
            } else if let Some((_, start)) = id.as_u64().and_then(|id| state.starts.remove(&id)) {
                finish_start(output, events, state, start, None, timeout).await?;
            }
        }
        (Some(id), Some(Value::String(method))) => {
            let request_id = RequestId::parse(&id).ok_or(())?;
            if state.interactions.contains_key(&request_id) {
                return Err(());
            }
            let rejection = if state.seen_server_requests.contains(&request_id) {
                Some((-32600, "Codex server request ID was already used"))
            } else if state.seen_server_requests.len() >= MAX_SERVER_REQUEST_IDS {
                Some((-32603, "Codex server request ID limit reached"))
            } else {
                None
            };
            if let Some((code, message)) = rejection {
                write_message(
                    output,
                    &json!({ "id": id, "error": { "code": code, "message": message } }),
                    Instant::now() + timeout,
                )
                .await?;
                return Ok(());
            }
            state.seen_server_requests.insert(request_id.clone());
            if let (Some(intent), Some(thread_id), Some(turn_id)) = (
                project_interaction(&method, &params, "pending"),
                native_id(&params, "threadId"),
                native_id(&params, "turnId"),
            ) {
                if state.interactions.len() >= QUEUE_CAPACITY {
                    return Err(());
                }
                state.next_interaction = state.next_interaction.checked_add(1).ok_or(())?;
                let handle = InteractionHandle::new(state.next_interaction.to_string());
                state.interactions.insert(
                    request_id,
                    PendingInteraction {
                        handle: handle.clone(),
                        intent: intent.clone(),
                        thread_id: thread_id.to_owned(),
                        dispatched: false,
                        decision_written: false,
                    },
                );
                publish(
                    events,
                    state,
                    Event::InteractionRequested {
                        session_id: thread_id.into(),
                        turn: events::identity(turn_id),
                        handle,
                        projection: intent,
                    },
                )?;
            } else {
                write_message(
                    output,
                    &json!({ "id": id, "error": { "code": -32601, "message": "Unsupported Codex server request" } }),
                    Instant::now() + timeout,
                ).await?;
            }
        }
        (None, Some(Value::String(method))) if method == "serverRequest/resolved" => {
            let id = params
                .get("requestId")
                .and_then(RequestId::parse)
                .ok_or(())?;
            let thread_id = params.get("threadId").and_then(Value::as_str).ok_or(())?;
            if let Some(pending) = state.interactions.remove(&id) {
                if pending.thread_id != thread_id {
                    return Err(());
                }
                events.push_back(Event::InteractionResolved {
                    handle: pending.handle,
                    session_id: thread_id.to_owned(),
                    resolution: if pending.decision_written {
                        InteractionResolution::Responded
                    } else {
                        InteractionResolution::Withdrawn
                    },
                });
            }
        }
        (None, Some(Value::String(method))) => {
            if let Some(event) = events::notification(&method, &params) {
                publish(events, state, event)?;
            }
        }
        _ => return Err(()),
    }
    Ok(())
}

fn event_turn(event: &mut Event) -> Option<(&str, &mut TurnIdentity)> {
    match event {
        Event::Started {
            session_id, turn, ..
        }
        | Event::ModelReported {
            session_id, turn, ..
        }
        | Event::Finished {
            session_id, turn, ..
        }
        | Event::Item {
            session_id, turn, ..
        }
        | Event::Text {
            session_id, turn, ..
        }
        | Event::InteractionRequested {
            session_id, turn, ..
        } => Some((session_id, turn)),
        _ => None,
    }
}

fn publish(events: &mut VecDeque<Event>, state: &mut State, mut event: Event) -> Result<(), ()> {
    if let Some((session_id, _)) = event_turn(&mut event)
        && let Some((_, start)) = state
            .starts
            .values_mut()
            .find(|(_, start)| start.session_id == session_id)
    {
        let payload = match &event {
            Event::Item { item, .. } => {
                item.key.value.len() + serde_json::to_vec(&item.projection).map_err(|_| ())?.len()
            }
            Event::Text { item, text, .. } => item.value.len() + text.len(),
            Event::InteractionRequested {
                handle, projection, ..
            } => handle.as_str().len() + serde_json::to_vec(projection).map_err(|_| ())?.len(),
            _ => 0,
        };
        let overhead = 2 * 1024;
        start.early_bytes += payload + overhead;
        if start.early_events.len() >= QUEUE_CAPACITY / 2 || start.early_bytes > EARLY_EVENT_BYTES {
            return Err(());
        }
        start.early_events.push(event);
        return Ok(());
    }
    if let Event::Started { session_id, .. } = &event
        && state
            .uncertain_starts
            .get(session_id)
            .is_none_or(|deadline| *deadline <= Instant::now())
    {
        return Ok(());
    }
    events.push_back(event);
    Ok(())
}

async fn finish_start(
    output: &mut (impl AsyncWrite + Unpin),
    events: &mut VecDeque<Event>,
    state: &mut State,
    start: PendingStart,
    result: Option<&Value>,
    timeout: Duration,
) -> Result<(), ()> {
    let native_turn = result.map(|value| &value["turn"]);
    let native_id = native_turn.and_then(|value| native_id(value, "id"));
    let terminal = native_turn
        .and_then(turn_status)
        .filter(is_terminal)
        .or_else(|| {
            start.early_events.iter().find_map(|event| match event {
                Event::Finished { turn, status, .. }
                    if Some(turn.native_id.as_str()) == native_id && is_terminal(status) =>
                {
                    Some(*status)
                }
                _ => None,
            })
        });
    let acknowledged = native_id.map(|id| TurnIdentity {
        native_id: id.into(),
        public_hint: Some(start.public_turn.clone()),
    });
    if terminal.is_none()
        && let Some(turn) = acknowledged.as_ref()
    {
        events.push_back(Event::Started {
            session_id: start.session_id.clone(),
            turn: turn.clone(),
            user: None,
        });
    }
    let mut updates = Vec::new();
    let mut timeline_open = true;
    for mut event in start.early_events {
        let matches = event_turn(&mut event).is_some_and(|(_, turn)| {
            if Some(turn.native_id.as_str()) == native_id {
                turn.public_hint = Some(start.public_turn.clone());
                true
            } else {
                false
            }
        });
        if let Event::InteractionRequested { handle, .. } = &event {
            let Some((id, _)) = state.interaction(handle) else {
                continue;
            };
            if !matches || terminal.is_some() {
                let id = id.clone();
                let pending = state.interactions.remove(&id);
                if let Some(message) =
                    interaction_reply(&id, pending.as_ref(), InteractionResponse::Reject)
                {
                    write_message(output, &message, Instant::now() + timeout).await?;
                }
                continue;
            }
        }
        if !matches {
            continue;
        }
        if terminal.is_some() && timeline_open {
            match event {
                Event::Item { item, .. } => updates.push(TimelineUpdate::Item(item)),
                Event::Text { item, text, .. } => updates.push(TimelineUpdate::Text { item, text }),
                Event::ModelReported { model, .. } => updates.push(TimelineUpdate::Model(model)),
                Event::Finished { status, .. } if is_terminal(&status) => timeline_open = false,
                _ => {}
            }
        } else if terminal.is_none() && !matches!(event, Event::Started { .. }) {
            events.push_back(event);
        }
    }
    if let (Some(status), Some(turn)) = (terminal, acknowledged) {
        let session_id = start.session_id;
        let event = if updates.is_empty() {
            Event::Finished {
                session_id,
                turn,
                status,
            }
        } else {
            Event::FinishedWithTimeline {
                session_id,
                turn,
                status,
                updates,
            }
        };
        events.push_back(event);
    }
    Ok(())
}

fn is_terminal(status: &TurnStatus) -> bool {
    matches!(
        status,
        TurnStatus::Completed | TurnStatus::Failed | TurnStatus::Stopped
    )
}
