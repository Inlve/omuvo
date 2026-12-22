# omuvo-codex-adapter

[简体中文](README.md) · English

This crate connects the Rust Runtime to a native Codex app-server over newline-delimited JSON on stdio. The Runtime owns session permissions, operation receipts, event projection, and client subscriptions defined by the [v1 session contract](../../../packages/contracts/v1/sessions.en.md).

The adapter initializes a process and reuses it for history listing and reading, thread creation, resumption, release, turn submission, and interruption. Reading history does not call `thread/resume`. Creating and resuming a thread requests a read-only sandbox with on-request approval. The Runtime checks the thread's workspace and controls write ownership.

Both `thread/start` and `thread/resume` pass the per-thread setting `thread_unload_delay_secs = 0`. Once the Runtime releases an idle lease, Codex can unload the thread immediately. This setting applies to the omuvo-managed thread and lives in the request. The Runtime still checks native unload before resuming it.

The event receiver carries thread notifications, command and file approvals, user input requests, and native interaction resolution. Sending an interaction response confirms that the frame was written to stdin. The separate `serverRequest/resolved` event confirms native resolution. Unsupported native requests receive an error. The adapter bounds frame size, queued requests, buffered events, and waits. A transport failure after dispatch leaves the outcome unknown.
