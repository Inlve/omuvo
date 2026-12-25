use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Body,
    extract::{
        Request, State,
        ws::{CloseFrame, Message as SocketMessage, WebSocket, WebSocketUpgrade, close_code},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use omuvo_protocol::{
    MAX_CONTROL_MESSAGE_BYTES, Message, Request as ProtocolRequest, decode_message,
};
use serde_json::{Value, json};
use tokio::{
    io::AsyncReadExt,
    net::TcpListener,
    sync::{Semaphore, mpsc, oneshot, watch},
    time::{Instant as TokioInstant, sleep_until, timeout},
};
use uuid::Uuid;

use crate::{Access, Runtime};

const PRINCIPAL: &str = "local-owner";
const TICKET_LIFETIME: Duration = Duration::from_secs(300);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(30);
const PONG_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_STATIC_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 16;
const MAX_OBSERVE_CONNECTIONS: usize = 8;
const REQUEST_QUEUE: usize = 16;

#[derive(Clone, Copy)]
struct ServerTimeouts {
    handshake: Duration,
    ping_interval: Duration,
    pong: Duration,
}

impl Default for ServerTimeouts {
    fn default() -> Self {
        Self {
            handshake: HANDSHAKE_TIMEOUT,
            ping_interval: PING_INTERVAL,
            pong: PONG_TIMEOUT,
        }
    }
}

#[derive(Clone, Copy)]
enum Role {
    Control,
    Observe,
}

#[derive(Default)]
struct Credentials {
    tickets: HashMap<String, (Role, Instant)>,
    sessions: HashMap<String, Role>,
}

#[derive(Clone)]
struct ServerState {
    runtime: Runtime,
    origin: Arc<str>,
    authority: Arc<str>,
    csp: HeaderValue,
    cookie_name: Arc<str>,
    credentials: Arc<Mutex<Credentials>>,
    sockets: Arc<Semaphore>,
    observe_sockets: Arc<Semaphore>,
    timeouts: ServerTimeouts,
    web_root: Arc<PathBuf>,
    shutdown: watch::Receiver<bool>,
}

pub struct Ready {
    origin: Arc<str>,
    controllers: [String; 2],
    observer: String,
}

impl Ready {
    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn access_url(&self) -> &str {
        &self.controllers[0]
    }

    pub fn observe_url(&self) -> &str {
        &self.observer
    }

    pub fn metadata(&self) -> Value {
        json!({
            "kind": "omuvo.runtime.ready",
            "origin": self.origin.as_ref(),
            "controlUrls": self.controllers,
            "observeUrl": self.observer,
        })
    }
}

pub struct PreparedServer {
    state: ServerState,
    listener: TcpListener,
    shutdown: watch::Sender<bool>,
    pub ready: Ready,
}

pub async fn prepare(runtime: Runtime, web_root: &Path) -> io::Result<PreparedServer> {
    prepare_with_timeouts(runtime, web_root, ServerTimeouts::default()).await
}

async fn prepare_with_timeouts(
    runtime: Runtime,
    web_root: &Path,
    timeouts: ServerTimeouts,
) -> io::Result<PreparedServer> {
    let web_root = tokio::fs::canonicalize(web_root).await?;
    if !tokio::fs::metadata(web_root.join("index.html"))
        .await?
        .is_file()
    {
        return Err(io::Error::other("missing web entry point"));
    }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    let authority: Arc<str> = Arc::from(address.to_string());
    let origin: Arc<str> = Arc::from(format!("http://{authority}"));
    let csp = HeaderValue::from_str(&format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self' ws://{authority}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    ))
    .map_err(io::Error::other)?;
    let mut credentials = Credentials::default();
    let expires_at = Instant::now() + TICKET_LIFETIME;
    let mut link = |role| {
        let ticket = random_token();
        let url = format!("{origin}/connect?token={ticket}");
        credentials.tickets.insert(ticket, (role, expires_at));
        url
    };
    let ready = Ready {
        origin: Arc::clone(&origin),
        controllers: [link(Role::Control), link(Role::Control)],
        observer: link(Role::Observe),
    };
    let (shutdown, receiver) = watch::channel(false);
    let state = ServerState {
        runtime,
        origin,
        authority,
        csp,
        cookie_name: Arc::from(format!("omuvo-v1-{}", address.port())),
        credentials: Arc::new(Mutex::new(credentials)),
        sockets: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
        observe_sockets: Arc::new(Semaphore::new(MAX_OBSERVE_CONNECTIONS)),
        timeouts,
        web_root: Arc::new(web_root),
        shutdown: receiver,
    };
    Ok(PreparedServer {
        state,
        listener,
        shutdown,
        ready,
    })
}

impl PreparedServer {
    pub async fn serve(
        self,
        terminate: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        let Self {
            state,
            listener,
            shutdown,
            ..
        } = self;
        let router = Router::new()
            .route("/connect", get(bootstrap))
            .route("/v1", get(upgrade))
            .fallback(asset)
            .layer(middleware::from_fn_with_state(state.clone(), security))
            .with_state(state.clone());
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                terminate.await;
                if let Ok(mut credentials) = state.credentials.lock() {
                    credentials.tickets.clear();
                    credentials.sessions.clear();
                }
                let _ = shutdown.send(true);
            })
            .await
    }
}

fn random_token() -> String {
    Uuid::new_v4().simple().to_string()
}

fn exact_header(headers: &HeaderMap, name: header::HeaderName, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    values.next().is_some_and(|value| value == expected) && values.next().is_none()
}

fn valid_fetch_site(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all("sec-fetch-site").iter();
    match values.next() {
        None => true,
        Some(value) => values.next().is_none() && (value == "same-origin" || value == "none"),
    }
}

async fn security(State(state): State<ServerState>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let origin_required = request.uri().path() == "/v1";
    let allowed = exact_header(headers, header::HOST, &state.authority)
        && ((!origin_required && !headers.contains_key(header::ORIGIN))
            || exact_header(headers, header::ORIGIN, &state.origin))
        && valid_fetch_site(headers);
    let mut response = if allowed && !*state.shutdown.borrow() {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    };
    let headers = response.headers_mut();
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, state.csp);
    response
}

async fn bootstrap(State(state): State<ServerState>, request: Request) -> Response {
    let Some(token) = request
        .uri()
        .query()
        .and_then(|query| query.strip_prefix("token="))
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(mut credentials) = state.credentials.lock() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some((role, deadline)) = credentials.tickets.remove(token) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if Instant::now() >= deadline {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let session = random_token();
    let cookie = format!(
        "{}={session}; Path=/; HttpOnly; SameSite=Strict",
        state.cookie_name
    );
    let Ok(cookie) = HeaderValue::from_str(&cookie) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    credentials.sessions.insert(session, role);
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, HeaderValue::from_static("/")),
            (header::SET_COOKIE, cookie),
        ],
    )
        .into_response()
}

fn authenticate(state: &ServerState, headers: &HeaderMap) -> Option<Role> {
    let mut matches = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|entry| entry.trim().split_once('='))
        .filter(|(name, _)| *name == state.cookie_name.as_ref());
    let (_, token) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    state.credentials.lock().ok()?.sessions.get(token).copied()
}

async fn asset(State(state): State<ServerState>, request: Request) -> Response {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if authenticate(&state, request.headers()).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request_path = request.uri().path().trim_start_matches('/');
    let relative_path = if request_path.is_empty() {
        "index.html"
    } else {
        request_path
    };
    if !relative_path.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    }) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let root = state.web_root.as_ref();
    let Ok(path) = tokio::fs::canonicalize(root.join(relative_path)).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !path.starts_with(root) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(metadata) = tokio::fs::metadata(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !metadata.is_file() || metadata.len() > MAX_STATIC_BYTES {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mime = match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    let cache_control = if relative_path.starts_with("assets/") {
        HeaderValue::from_static("private, max-age=31536000, immutable")
    } else {
        HeaderValue::from_static("no-store")
    };
    if request.method() == Method::HEAD {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
                (header::CONTENT_LENGTH, HeaderValue::from(metadata.len())),
                (header::CACHE_CONTROL, cache_control),
            ],
        )
            .into_response();
    }
    let Ok(file) = tokio::fs::File::open(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_STATIC_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .is_err()
        || bytes.len() as u64 > MAX_STATIC_BYTES
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (header::CACHE_CONTROL, cache_control),
        ],
        Body::from(bytes),
    )
        .into_response()
}

async fn upgrade(
    State(state): State<ServerState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let access = match authenticate(&state, &headers) {
        Some(Role::Control) => Access::Control,
        Some(Role::Observe) => Access::Observe,
        None => return StatusCode::UNAUTHORIZED.into_response(),
    };
    let observe_slot = if access == Access::Observe {
        let Ok(slot) = Arc::clone(&state.observe_sockets).try_acquire_owned() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        Some(slot)
    } else {
        None
    };
    let Ok(slot) = Arc::clone(&state.sockets).try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok((connection, mut outbound)) = state.runtime.connect(PRINCIPAL, access) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let connection = Arc::new(connection);
    let timeouts = state.timeouts;
    upgrade
        .read_buffer_size(MAX_CONTROL_MESSAGE_BYTES)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_CONTROL_MESSAGE_BYTES * 2)
        .max_frame_size(MAX_CONTROL_MESSAGE_BYTES)
        .max_message_size(MAX_CONTROL_MESSAGE_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _slot = slot;
            let _observe_slot = observe_slot;
            let (control_tx, mut control_rx) = mpsc::channel::<ProtocolRequest>(REQUEST_QUEUE);
            let (read_tx, mut read_rx) = mpsc::channel::<ProtocolRequest>(REQUEST_QUEUE);
            let (done, mut closed) = oneshot::channel();
            let control_connection = Arc::clone(&connection);
            let read_connection = Arc::clone(&connection);
            let (handshake_done, handshake_ready) = oneshot::channel::<()>();
            tokio::spawn(async move {
                let mut handshake_tx = Some(handshake_done);
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut closed => break,
                        request = control_rx.recv() => {
                            let Some(request) = request else { break };
                            let is_hello = matches!(request, ProtocolRequest::Hello { .. });
                            if !control_connection.request(request).await {
                                break;
                            }
                            if is_hello
                                && let Some(tx) = handshake_tx.take()
                            {
                                let _ = tx.send(());
                            }
                        }
                    }
                }
            });
            tokio::spawn(async move {
                if handshake_ready.await.is_err() {
                    return;
                }
                let permits = Arc::new(Semaphore::new(4));
                let mut tasks = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        biased;
                        Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                            if !matches!(result, Ok(true)) {
                                break;
                            }
                        }
                        request = read_rx.recv() => {
                            let Some(request) = request else { break };
                            let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                                if !read_connection.request(request).await {
                                    break;
                                }
                                continue;
                            };
                            let conn = Arc::clone(&read_connection);
                            tasks.spawn(async move {
                                let _permit = permit;
                                conn.request(request).await
                            });
                        }
                    }
                }
                tasks.abort_all();
            });
            let mut shutdown = state.shutdown;
            let mut handshaked = false;
            let handshake_deadline = TokioInstant::now() + timeouts.handshake;
            let mut next_ping = TokioInstant::now() + timeouts.ping_interval;
            let mut pong_deadline: Option<TokioInstant> = None;
            let reason = if *shutdown.borrow() {
                close_code::AWAY
            } else {
                loop {
                    let deadline = match (handshaked, pong_deadline) {
                        (false, Some(pong)) => handshake_deadline.min(pong),
                        (false, None) => handshake_deadline,
                        (true, Some(pong)) => pong,
                        (true, None) => next_ping,
                    };
                    tokio::select! {
                        _ = shutdown.changed() => break close_code::AWAY,
                        _ = sleep_until(deadline) => {
                            if !handshaked && TokioInstant::now() >= handshake_deadline {
                                break close_code::POLICY;
                            }
                            if pong_deadline.is_some_and(|pong| TokioInstant::now() >= pong) {
                                break close_code::AWAY;
                            }
                            if !matches!(timeout(WRITE_TIMEOUT, socket.send(SocketMessage::Ping(Vec::new().into()))).await, Ok(Ok(()))) {
                                break close_code::AWAY;
                            }
                            next_ping = TokioInstant::now() + timeouts.ping_interval;
                            pong_deadline = Some(TokioInstant::now() + timeouts.pong);
                        }
                        message = outbound.recv() => {
                            let Some(message) = message else { break close_code::AWAY };
                            let Ok(encoded) = serde_json::to_string(&message) else { break close_code::ERROR };
                            if encoded.len() > MAX_CONTROL_MESSAGE_BYTES {
                                break close_code::SIZE;
                            }
                            if !matches!(timeout(WRITE_TIMEOUT, socket.send(SocketMessage::Text(encoded.into()))).await, Ok(Ok(()))) {
                                break close_code::AWAY;
                            }
                        }
                        incoming = socket.recv() => match incoming {
                            Some(Ok(SocketMessage::Text(text))) => {
                                pong_deadline = None;
                                next_ping = TokioInstant::now() + timeouts.ping_interval;
                                let Ok(Message::Request(request)) = decode_message(text.as_bytes()) else { break close_code::INVALID };
                                let is_hello = matches!(request, ProtocolRequest::Hello { .. });
                                let is_slow_read = handshaked && matches!(
                                    request,
                                    ProtocolRequest::SessionList { .. }
                                        | ProtocolRequest::SessionHistory { .. }
                                        | ProtocolRequest::AgentInspect { .. }
                                        | ProtocolRequest::WorkbenchRead { .. }
                                );
                                if is_hello {
                                    handshaked = true;
                                }
                                let tx = if is_slow_read { &read_tx } else { &control_tx };
                                if tx.try_send(request).is_err() {
                                    break close_code::POLICY;
                                }
                            }
                            Some(Ok(SocketMessage::Ping(_) | SocketMessage::Pong(_))) => {
                                pong_deadline = None;
                                next_ping = TokioInstant::now() + timeouts.ping_interval;
                            }
                            Some(Ok(SocketMessage::Binary(_))) => break close_code::UNSUPPORTED,
                            Some(Ok(SocketMessage::Close(_))) | Some(Err(_)) | None => break close_code::NORMAL,
                        }
                    }
                }
            };
            drop(read_tx);
            let _ = done.send(());
            close(&mut socket, reason).await;
        })
}

async fn close(socket: &mut WebSocket, code: u16) {
    let _ = timeout(
        WRITE_TIMEOUT,
        socket.send(SocketMessage::Close(Some(CloseFrame {
            code,
            reason: "".into(),
        }))),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_fetch_site_rejects_duplicate_and_cross_site_headers() {
        let mut headers = HeaderMap::new();
        assert!(valid_fetch_site(&headers));

        headers.append("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(valid_fetch_site(&headers));

        headers.append("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!valid_fetch_site(&headers));

        let mut single_cross = HeaderMap::new();
        single_cross.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!valid_fetch_site(&single_cross));

        let mut none_site = HeaderMap::new();
        none_site.insert("sec-fetch-site", HeaderValue::from_static("none"));
        assert!(valid_fetch_site(&none_site));
    }

    #[cfg(unix)]
    async fn ws_connect(origin: &str, access_url: &str) -> tokio::net::TcpStream {
        use tokio::io::AsyncWriteExt;

        let authority = origin.strip_prefix("http://").unwrap();
        let path_and_query = access_url.strip_prefix(origin).unwrap();
        let mut bootstrap = tokio::net::TcpStream::connect(authority).await.unwrap();
        bootstrap
            .write_all(
                format!(
                    "GET {path_and_query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut resp = Vec::new();
        bootstrap.read_to_end(&mut resp).await.unwrap();
        let text = String::from_utf8(resp).unwrap();
        let set_cookie = text
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap();
        let cookie = set_cookie.split(';').next().unwrap();

        let mut ws = tokio::net::TcpStream::connect(authority).await.unwrap();
        ws.write_all(
            format!(
                "GET /v1 HTTP/1.1\r\nHost: {authority}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            ws.read_exact(&mut byte).await.unwrap();
            head.push(byte[0]);
        }
        assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101 "));
        ws
    }

    #[cfg(unix)]
    async fn ws_send_text(ws: &mut tokio::net::TcpStream, payload: &str) {
        use tokio::io::AsyncWriteExt;

        let bytes = payload.as_bytes();
        let mut frame = vec![0x81u8];
        if bytes.len() < 126 {
            frame.push(0x80 | bytes.len() as u8);
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        frame.extend_from_slice(&mask);
        for (i, b) in bytes.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        ws.write_all(&frame).await.unwrap();
    }

    #[cfg(unix)]
    async fn ws_recv_frame(ws: &mut tokio::net::TcpStream) -> (u8, Vec<u8>) {
        let mut header = [0u8; 2];
        ws.read_exact(&mut header).await.unwrap();
        let opcode = header[0] & 0x0f;
        let len_code = header[1] & 0x7f;
        let len = if len_code == 126 {
            let mut ext = [0u8; 2];
            ws.read_exact(&mut ext).await.unwrap();
            u16::from_be_bytes(ext) as usize
        } else {
            len_code as usize
        };
        let mut body = vec![0u8; len];
        if len > 0 {
            ws.read_exact(&mut body).await.unwrap();
        }
        (opcode, body)
    }

    #[cfg(unix)]
    async fn start_timeout_server(
        timeouts: ServerTimeouts,
    ) -> (
        PathBuf,
        String,
        String,
        oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("omuvo-srv-to-{}", Uuid::new_v4()));
        let web_root = root.join("web");
        std::fs::create_dir_all(&web_root).unwrap();
        std::fs::write(
            web_root.join("index.html"),
            "<!doctype html><title>t</title>",
        )
        .unwrap();
        let executable = root.join("codex-fixture");
        let fixture = include_str!("../tests/fixtures/core-native.mjs")
            .replace(
                "__OMUVO_WORKSPACE__",
                &serde_json::to_string(&root).unwrap(),
            )
            .replace(
                "__OMUVO_TEST_JOURNAL__",
                &serde_json::to_string(&root.join("calls")).unwrap(),
            )
            .replace("__OMUVO_HISTORY__", "[]");
        std::fs::write(&executable, fixture).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = Runtime::open(&executable, &root, &root.join("state"))
            .await
            .unwrap();
        let prepared = prepare_with_timeouts(runtime, &web_root, timeouts)
            .await
            .unwrap();
        let origin = prepared.ready.origin().to_owned();
        let access_url = prepared.ready.access_url().to_owned();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = prepared
                .serve(async move {
                    let _ = stop_rx.await;
                })
                .await;
        });
        (root, origin, access_url, stop_tx, task)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn closes_socket_when_handshake_or_pong_times_out() {
        let (root, origin, access_url, stop, task) = start_timeout_server(ServerTimeouts {
            handshake: Duration::from_millis(80),
            ping_interval: Duration::from_secs(5),
            pong: Duration::from_millis(80),
        })
        .await;
        let mut ws = ws_connect(&origin, &access_url).await;
        let (opcode, body) = timeout(Duration::from_secs(2), ws_recv_frame(&mut ws))
            .await
            .unwrap();
        assert_eq!(opcode, 8);
        assert_eq!(u16::from_be_bytes([body[0], body[1]]), close_code::POLICY);
        let _ = stop.send(());
        let _ = task.await;
        let _ = std::fs::remove_dir_all(root);

        let (root, origin, access_url, stop, task) = start_timeout_server(ServerTimeouts {
            handshake: Duration::from_secs(5),
            ping_interval: Duration::from_millis(80),
            pong: Duration::from_millis(80),
        })
        .await;
        let mut ws = ws_connect(&origin, &access_url).await;
        let hello = json!({
            "kind": "request",
            "method": "Protocol.hello",
            "requestId": "h1",
            "params": { "supportedVersions": ["1"], "requestedCapabilities": ["Session.list"] }
        });
        ws_send_text(&mut ws, &hello.to_string()).await;
        let mut saw_ping = false;
        let close = timeout(Duration::from_secs(2), async {
            loop {
                let (opcode, body) = ws_recv_frame(&mut ws).await;
                if opcode == 9 {
                    saw_ping = true;
                } else if opcode == 8 {
                    break u16::from_be_bytes([body[0], body[1]]);
                }
            }
        })
        .await
        .unwrap();
        assert!(saw_ping);
        assert_eq!(close, close_code::AWAY);
        let _ = stop.send(());
        let _ = task.await;
        let _ = std::fs::remove_dir_all(root);
    }
}
