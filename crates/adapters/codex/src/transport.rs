use std::{
    collections::HashMap,
    fmt,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use omuvo_protocol::{ApprovalDecision, Interaction};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    time::{Instant, timeout_at},
};

use crate::{InteractionResponse, project_interaction, projection::valid_answers};

#[cfg(test)]
mod tests;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const QUEUE_CAPACITY: usize = 64;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RequestId {
    Number(i64),
    Text(String),
}

impl RequestId {
    fn parse(value: &Value) -> Option<Self> {
        if let Some(number) = value.as_i64() {
            return Some(Self::Number(number));
        }
        value.as_str().map(|text| Self::Text(text.to_owned()))
    }

    fn to_value(&self) -> Value {
        match self {
            Self::Number(number) => json!(number),
            Self::Text(text) => json!(text),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Error {
    SpawnFailed,
    Unavailable,
    Busy,
    InvalidRequest,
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
            Self::NativeRejected { code } => {
                write!(formatter, "Codex rejected the request ({code})")
            }
            Self::OutcomeUnknown => formatter.write_str("Codex request outcome is unknown"),
        }
    }
}

impl std::error::Error for Error {}

pub enum Event {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    InteractionResolved {
        id: RequestId,
        thread_id: String,
        response_written: bool,
    },
}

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
    },
    Respond {
        id: RequestId,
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
                event_sender,
                timeout,
            )
            .await;
            let _ = child.kill().await;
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
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.dispatch(Action::Request { id, method, params }).await
    }

    pub(crate) async fn respond(
        &self,
        id: &RequestId,
        response: InteractionResponse,
    ) -> Result<(), Error> {
        self.dispatch(Action::Respond {
            id: id.clone(),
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
    intent: Interaction,
    thread_id: String,
    dispatched: bool,
    decision_written: bool,
}

#[derive(Default)]
struct State {
    replies: HashMap<u64, Reply>,
    interactions: HashMap<RequestId, PendingInteraction>,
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
    loop {
        let result = tokio::select! {
            frame = frames.recv() => {
                let Some(frame) = frame else { break };
                write_frame(&mut output, frame, &mut state).await
            }
            message = read_frame(&mut input, &mut line) => {
                let Ok(message) = message else { break };
                receive(&mut output, &events, &mut state, message, timeout).await
            }
            _ = events.closed() => break,
        };
        if result.is_err() {
            break;
        }
    }
}

async fn read_frame(
    input: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> Result<Value, ()> {
    loop {
        let chunk = input.fill_buf().await.map_err(|_| ())?;
        if chunk.is_empty() {
            return Err(());
        }
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let len = end.map_or(chunk.len(), |index| index + 1);
        if line.len() + len > MAX_FRAME_BYTES {
            return Err(());
        }
        line.extend_from_slice(&chunk[..len]);
        input.consume(len);
        if end.is_some() {
            let parsed = serde_json::from_slice(line).map_err(|_| ());
            line.clear();
            return parsed;
        }
    }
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
    let (message, request_id, interaction_dispatch) = match action {
        Action::Send(message) => (message, None, None),
        Action::Request { id, method, params } => {
            state.replies.retain(|_, waiting| !waiting.is_closed());
            if state.replies.len() >= QUEUE_CAPACITY {
                let _ = reply.send(Err(Error::Busy));
                return Ok(());
            }
            (
                json!({ "id": id, "method": method, "params": params }),
                Some(id),
                None,
            )
        }
        Action::Respond { id, response } => {
            let decision = !matches!(&response, InteractionResponse::Reject);
            let Some(message) = interaction_reply(&id, state.interactions.get(&id), response)
            else {
                let _ = reply.send(Err(Error::InvalidRequest));
                return Ok(());
            };
            (message, None, Some((id, decision)))
        }
    };

    if !write_message(output, &message, deadline).await? {
        let _ = reply.send(Err(Error::InvalidRequest));
        return Ok(());
    }
    if let Some(id) = request_id {
        state.replies.insert(id, reply);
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
    events: &mpsc::Sender<Event>,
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
            if let Some(reply) = id.as_u64().and_then(|id| state.replies.remove(&id)) {
                let result = match (message.remove("result"), message.remove("error")) {
                    (Some(result), None) => Ok(result),
                    (None, Some(error)) => error
                        .get("code")
                        .and_then(Value::as_i64)
                        .map_or(Err(Error::OutcomeUnknown), |code| {
                            Err(Error::NativeRejected { code })
                        }),
                    _ => Err(Error::OutcomeUnknown),
                };
                let _ = reply.send(result);
            }
        }
        (Some(id), Some(Value::String(method))) => {
            let request_id = RequestId::parse(&id).ok_or(())?;
            if let (Some(intent), Some(thread_id)) = (
                project_interaction(&method, &params, "pending"),
                params.get("threadId").and_then(Value::as_str),
            ) {
                if state.interactions.len() >= QUEUE_CAPACITY
                    || state.interactions.contains_key(&request_id)
                {
                    return Err(());
                }
                state.interactions.insert(
                    request_id.clone(),
                    PendingInteraction {
                        intent,
                        thread_id: thread_id.to_owned(),
                        dispatched: false,
                        decision_written: false,
                    },
                );
                events
                    .try_send(Event::Request {
                        id: request_id,
                        method,
                        params,
                    })
                    .map_err(|_| ())?;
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
            if let Some(pending) = state.interactions.get(&id) {
                if pending.thread_id != thread_id {
                    return Err(());
                }
                let response_written = pending.decision_written;
                state.interactions.remove(&id);
                events
                    .try_send(Event::InteractionResolved {
                        id,
                        thread_id: thread_id.to_owned(),
                        response_written,
                    })
                    .map_err(|_| ())?;
            }
        }
        (None, Some(Value::String(method))) => {
            if params.get("threadId").and_then(Value::as_str).is_some()
                || method == "thread/started"
            {
                events
                    .try_send(Event::Notification { method, params })
                    .map_err(|_| ())?;
            }
        }
        _ => return Err(()),
    }
    Ok(())
}
