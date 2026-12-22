# v1 local transport

English · [简体中文](transport.md)

The Rust Runtime serves the built Web app and the v1 protocol from a single HTTP origin on 127.0.0.1. It chooses an available port at launch. The desktop shell and browser use the same protocol endpoint. Remote networking and device pairing have separate contracts.

## Startup and access

Launch omuvo-runtime with a local Codex executable on PATH and a built Web bundle in apps/web/dist. Use --codex, --workspace, --state-dir, and --web-root to supply explicit paths. Their environment fallbacks are OMUVO_CODEX_EXECUTABLE, OMUVO_RUNTIME_WORKSPACE, OMUVO_RUNTIME_STATE_DIR, and OMUVO_WEB_ROOT. The workspace defaults to the launch directory. Runtime state defaults to ~/.omuvo/runtime-v1 and must use a private directory outside a Git checkout.

The normal command prints one single-use controller URL to stdout. Open the URL within five minutes. GET /connect?token=… consumes the ticket, sets an HttpOnly, SameSite=Strict session cookie, and redirects to /. Use separate browser profiles or cookie jars for independent sessions. A restarted Runtime issues new tickets and cookies. Stop the Runtime to revoke its issued access.

When a trusted parent process launches the Runtime with --ready-json and captures its stdout privately, the Runtime writes a single newline-terminated JSON object.

```json
{
  "kind": "omuvo.runtime.ready",
  "origin": "http://127.0.0.1:43210",
  "controlUrls": [
    "http://127.0.0.1:43210/connect?token=…",
    "http://127.0.0.1:43210/connect?token=…"
  ],
  "observeUrl": "http://127.0.0.1:43210/connect?token=…"
}
```

The two controller links bind independent credentials to the same local principal. The observer link allows read-only sessions and subscriptions, subject to capability negotiation and authorization. Access links and cookies are bearer credentials. Keep raw launcher output private and display only the intended user-facing access link.

## Frames and recovery

Open ws://127.0.0.1:<port>/v1 using the same-origin cookie. The upgrade requires the exact Host and Origin for the assigned loopback address. The transport uses UTF-8 WebSocket text messages. Each complete message carries a single v1 JSON envelope. Frames and reassembled messages are limited to 65,536 bytes. The first valid request is Protocol.hello. Responses and subscription events share the socket.

The Runtime closes the socket on malformed or unsupported data, queue exhaustion, or a blocked writer. An uncorrelated invalid frame has no response envelope. Reconnect using the same browser session, negotiate again and subscribe with the last cursor the client applied. A write that may have reached the Runtime is recovered through Operation.get with its original operation ID. A closed socket never confirms a write failed. See the [common contract](core.en.md) and the [session contract](sessions.en.md).

The service limits concurrent WebSockets to 16 and queues at most 16 incoming requests per socket. A disconnected socket drops queued requests that have not started. An in-flight command can still produce a receipt or Agent output after the socket closes. The Web asset response uses a same-origin content security policy and a no-referrer policy. Launcher responses omit payloads and credentials from ordinary diagnostics.
