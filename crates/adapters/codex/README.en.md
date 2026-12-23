# omuvo-codex-adapter

[简体中文](README.md) · English

The adapter declares the default `codex` [Agent profile](../../agent-core/README.en.md) and converts session directories, native IDs, timestamps, and create and turn results to typed values. After dispatch, a missing native ID leaves the Runtime reporting an unknown outcome.

For app-server 0.172.0, Profile inspection requests one page of up to 32 visible models using `model/list`. It reports only models that support text, their supported reasoning efforts, and image support. Unsupported versions keep the default text path. Known choices are checked again before dispatch. Native overrides can remain in effect for subsequent turns.

Model observation is independent of catalog lookup and per-turn overrides. A reported `thread.model` is the loaded configuration or the last persisted thread configuration. Creation and resumption prefer the native response's `model`. These fields do not establish which model handled an individual turn. App-server turn history does not expose the actual execution model, so the adapter does not infer it from request options, catalog defaults, or log files. If the native `model/rerouted` event reports a destination model, the adapter associates it only with the turn named by that event.

This crate connects the Rust Runtime to a native Codex app-server over newline-delimited JSON on stdio. The adapter projects native history and events into typed results. The Runtime owns session permissions, operation receipts, and client subscriptions defined by the [v1 session contract](../../../packages/contracts/v1/sessions.en.md).

The adapter initializes a process and reuses it for history listing and reading, thread creation, resumption, release, turn submission, and interruption. Reading history does not call `thread/resume`. Creating and resuming a thread requests a read-only sandbox with on-request approval. The Runtime checks the thread's workspace and controls write ownership.

The normal history projection reads up to 16 turns and 64 items per turn. A page request uses the same read-only native call and can project up to 128 turns and 256 items per turn. If a turn exceeds that item cap, the page's continuous coverage starts with that turn's retained suffix. Native response size still limits which histories can be read. Codex does not attest that the returned turns start at the beginning of the session, so the oldest available item can have unknown earlier coverage.

The verified Codex app-server version for image input is 0.172.0. The adapter checks the reported version when initializing each instance. It sends the PNG as an inline data URL in the native `turn/start` input, and projects native user-image records as placeholders. Other or unreported app-server versions continue to support the existing text path. Codex and the configured provider can receive and retain the image. Individual model compatibility depends on the native configuration.

Ordinary protocol frames are limited to 8 MiB. The reader checks the envelope of a larger reply up to 32 MiB without projecting its history. If its ID identifies a pending or recently abandoned `thread/read`, the read fails with a resource limit error and the process remains available to other sessions. Larger or ambiguous frames close the transport. Active requests retain their IDs, and recently abandoned history requests share the remaining slots of a 128-ID window. The Runtime observes transport closure after the child process cleanup.

Both `thread/start` and `thread/resume` pass the per-thread setting `thread_unload_delay_secs = 0`. Once the Runtime releases an idle lease, Codex can unload the thread immediately. This setting applies to the omuvo-managed thread and lives in the request. The Runtime still checks native unload before resuming it.

The adapter buffers early turn events within count and byte limits. A valid `turn/start` response associates matching events with the reserved turn. If terminal evidence has already arrived, the adapter delivers matching timeline updates with the terminal result. It rejects buffered approvals for other turns or for starts that fail, time out, or already finished. After an ambiguous reply, a late start notification in the original request window still requires the Runtime's ownership and native ID checks.

The event receiver carries typed turn, timeline, release, and interaction events. Approvals and input requests use a distinct opaque handle for each request. Sending an interaction response confirms its frame was written to stdin. The separate `serverRequest/resolved` event confirms native resolution. Unsupported native requests receive an error. A transport failure after dispatch leaves the outcome unknown.

When the 64-event channel fills, the adapter holds one bounded batch in order and pauses native reads while continuing to service outgoing frames. A consumer that makes no progress for the configured request timeout closes the transport.

Resolution notifications identify a native request ID and thread. The adapter requires unique server request IDs within each connection because delayed resolutions would be ambiguous after reuse. It rejects a reused ID and closes the connection if two requests claim the same pending ID. The adapter tracks at most 4,096 IDs and rejects additional server requests on that connection when the limit is reached.
