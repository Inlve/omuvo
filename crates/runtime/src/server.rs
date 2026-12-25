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
use omuvo_protocol::{MAX_CONTROL_MESSAGE_BYTES, Message, decode_message};
use serde_json::{Value, json};
use tokio::{
    io::AsyncReadExt,
    net::TcpListener,
    sync::{Semaphore, mpsc, oneshot, watch},
    time::timeout,
};
use uuid::Uuid;

use crate::{Access, Runtime};

const PRINCIPAL: &str = "local-owner";
const TICKET_LIFETIME: Duration = Duration::from_secs(300);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_STATIC_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 16;
const REQUEST_QUEUE: usize = 16;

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

async fn security(State(state): State<ServerState>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let origin_required = request.uri().path() == "/v1";
    let allowed = exact_header(headers, header::HOST, &state.authority)
        && ((!origin_required && !headers.contains_key(header::ORIGIN))
            || exact_header(headers, header::ORIGIN, &state.origin))
        && (!headers.contains_key("sec-fetch-site")
            || headers
                .get("sec-fetch-site")
                .is_some_and(|value| value == "same-origin" || value == "none"));
    let mut response = if allowed && !*state.shutdown.borrow() {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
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
    if request.method() == Method::HEAD {
        return StatusCode::OK.into_response();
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
    ([(header::CONTENT_TYPE, mime)], Body::from(bytes)).into_response()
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
    let Ok(slot) = Arc::clone(&state.sockets).try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok((mut connection, mut outbound)) = state.runtime.connect(PRINCIPAL, access) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    upgrade
        .read_buffer_size(MAX_CONTROL_MESSAGE_BYTES)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_CONTROL_MESSAGE_BYTES * 2)
        .max_frame_size(MAX_CONTROL_MESSAGE_BYTES)
        .max_message_size(MAX_CONTROL_MESSAGE_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _slot = slot;
            let (dispatch, mut incoming) = mpsc::channel(REQUEST_QUEUE);
            let (done, mut closed) = oneshot::channel();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut closed => break,
                        request = incoming.recv() => {
                            let Some(request) = request else { break };
                            if !connection.request(request).await {
                                break;
                            }
                        }
                    }
                }
            });
            let mut shutdown = state.shutdown;
            let reason = if *shutdown.borrow() {
                close_code::AWAY
            } else {
                loop {
                    tokio::select! {
                        _ = shutdown.changed() => break close_code::AWAY,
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
                                let Ok(Message::Request(request)) = decode_message(text.as_bytes()) else { break close_code::INVALID };
                                if dispatch.try_send(request).is_err() {
                                    break close_code::POLICY;
                                }
                            }
                            Some(Ok(SocketMessage::Ping(_) | SocketMessage::Pong(_))) => {}
                            Some(Ok(SocketMessage::Binary(_))) => break close_code::UNSUPPORTED,
                            Some(Ok(SocketMessage::Close(_))) | Some(Err(_)) | None => break close_code::NORMAL,
                        }
                    }
                }
            };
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
