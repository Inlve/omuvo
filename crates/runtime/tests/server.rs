#![cfg(all(unix, feature = "server"))]

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use omuvo_runtime::{Runtime, server};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
};

struct Sandbox {
    root: PathBuf,
    web_root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("omuvo-server-{}", uuid::Uuid::new_v4()));
        let web_root = root.join("web");
        fs::create_dir_all(&web_root).unwrap();
        fs::write(
            web_root.join("index.html"),
            "<!doctype html><title>test</title>",
        )
        .unwrap();
        Self { root, web_root }
    }

    async fn start(
        &self,
    ) -> (
        String,
        String,
        oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let executable = self.root.join("codex-fixture");
        let fixture = include_str!("fixtures/core-native.mjs")
            .replace(
                "__OMUVO_WORKSPACE__",
                &serde_json::to_string(&self.root).unwrap(),
            )
            .replace(
                "__OMUVO_TEST_JOURNAL__",
                &serde_json::to_string(&self.root.join("calls")).unwrap(),
            )
            .replace("__OMUVO_HISTORY__", "[]");
        fs::write(&executable, fixture).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = Runtime::open(&executable, &self.root, &self.root.join("state"))
            .await
            .unwrap();
        let prepared = server::prepare(runtime, &self.web_root).await.unwrap();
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
        (origin, access_url, stop_tx, task)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpReply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

async fn send_raw(authority: &str, request: &str) -> HttpReply {
    let mut stream = TcpStream::connect(authority).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    HttpReply {
        status,
        headers,
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn enforces_security_headers_host_origin_and_single_use_bootstrap() {
    let sandbox = Sandbox::new();
    let (origin, access_url, stop, task) = sandbox.start().await;
    let authority = origin.strip_prefix("http://").unwrap();
    let path_and_query = access_url.strip_prefix(&origin).unwrap();

    let wrong_host = send_raw(
        authority,
        "GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(wrong_host.status, 403);

    let cross_origin = send_raw(
        authority,
        &format!("GET / HTTP/1.1\r\nHost: {authority}\r\nOrigin: http://evil.example\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(cross_origin.status, 403);

    let cross_site = send_raw(
        authority,
        &format!("GET / HTTP/1.1\r\nHost: {authority}\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(cross_site.status, 403);

    let duplicate_fetch_site = send_raw(
        authority,
        &format!(
            "GET / HTTP/1.1\r\nHost: {authority}\r\nSec-Fetch-Site: same-origin\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(duplicate_fetch_site.status, 403);

    let unauth_asset = send_raw(
        authority,
        &format!("GET / HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(unauth_asset.status, 401);

    let bootstrap = send_raw(
        authority,
        &format!("GET {path_and_query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(bootstrap.status, 303);
    assert_eq!(bootstrap.header("location"), Some("/"));
    assert_eq!(bootstrap.header("cache-control"), Some("no-store"));
    assert_eq!(bootstrap.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(bootstrap.header("x-content-type-options"), Some("nosniff"));
    assert!(bootstrap.header("content-security-policy").is_some());
    let set_cookie = bootstrap.header("set-cookie").unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    let cookie = set_cookie.split(';').next().unwrap();

    let replay = send_raw(
        authority,
        &format!("GET {path_and_query} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(replay.status, 401);

    let asset = send_raw(
        authority,
        &format!(
            "GET / HTTP/1.1\r\nHost: {authority}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(asset.status, 200);
    assert!(asset.body.contains("<title>test</title>"));

    let head = send_raw(
        authority,
        &format!(
            "HEAD / HTTP/1.1\r\nHost: {authority}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(head.status, 200);
    assert_eq!(
        head.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        head.header("content-length"),
        Some(asset.body.len().to_string().as_str())
    );
    assert!(head.body.is_empty());

    let traversal = send_raw(
        authority,
        &format!("GET /../Cargo.toml HTTP/1.1\r\nHost: {authority}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert_eq!(traversal.status, 404);

    let ws_unauth = send_raw(
        authority,
        &format!(
            "GET /v1 HTTP/1.1\r\nHost: {authority}\r\nOrigin: {origin}\r\nUpgrade: websocket\r\nConnection: Upgrade, close\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(ws_unauth.status, 401);

    let ws_no_origin = send_raw(
        authority,
        &format!(
            "GET /v1 HTTP/1.1\r\nHost: {authority}\r\nCookie: {cookie}\r\nUpgrade: websocket\r\nConnection: Upgrade, close\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(ws_no_origin.status, 403);

    let ws_wrong_origin = send_raw(
        authority,
        &format!(
            "GET /v1 HTTP/1.1\r\nHost: {authority}\r\nOrigin: http://evil.example\r\nCookie: {cookie}\r\nUpgrade: websocket\r\nConnection: Upgrade, close\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(ws_wrong_origin.status, 403);

    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}
