# omuvo-runtime

[简体中文](README.md) · English

The Runtime is responsible for sessions, agent profiles, approvals, subscriptions, and harness adaptation. Its protocol boundary is specified in the [v1 session contract](../../packages/contracts/v1/sessions.en.md).

Connection negotiation intersects actions supported by available [Agent profiles](../agent-core/README.en.md) with connection permissions. Clients that request profile discovery receive the available profiles in the handshake. The Runtime routes reads and writes by each session's assigned profile and verifies authorization, session state, and resume support. The database namespaces native session IDs by profile while preserving legacy Codex public IDs and receipts.

The Rust Runtime reuses one local Codex `app-server` process. Claude Code uses a process per turn, starting with a reserved UUID and continuing with native `--resume`. Opening history reads the native record. Sending a draft checks the workspace and revision, reserves the session's write slot, and resumes as needed. A Codex write lease expires after one idle minute or when the idle lease budget is reached. The Runtime waits for confirmed unload before resuming it. The Runtime reserves capacity for up to 16 empty sessions. An empty Claude session exists only for the lifetime of the current Runtime until the native CLI persists it.

Responses and session events share one bounded queue per authenticated connection. A subscription joins the authority's snapshot and event sequence atomically. A returning client can replay up to 64 recent changes with a cursor scoped to its principal, session, and receipt visibility. A change of visibility, cursor expiry, Runtime restart, or projection eviction triggers a new snapshot. Closing a client releases observation resources independently of the native turn.

Receipts remain queryable for 24 hours. The ledger retains principal and operation IDs after expiry to prevent duplicate execution. Each database holds up to 65,536 operation IDs including expired entries. At capacity, existing queries remain available within their retention window and new operations return `resource_exhausted`. Safe rotation is pending. Never delete the ledger to retry an operation with an unknown outcome.

The private state directory contains the SQLite operation ledger, native-to-public identity mappings, workspace bindings, and cursor authentication key. The Runtime records acceptance and dispatch before native actions, reports interrupted unconfirmed operations as `outcomeUnknown`, and keeps their IDs reserved across restart. Each Agent owns its conversation history. A native turn without verifiable completion continues to block new writes after restart.

The default launcher looks for `codex` and `claude` on PATH. Use `--codex PATH` or `OMUVO_CODEX_EXECUTABLE` to select Codex and `--claude PATH` or `OMUVO_CLAUDE_EXECUTABLE` to select Claude Code. When executable paths are configured, only the specified adapters are loaded. A client must request profile discovery to create sessions on a Claude-only Runtime. Claude supports streaming text, cancellation, and history within the configured workspace. Tool execution and approvals are outside the Claude adapter scope. See the [development guide](../../docs/development.md) for startup and verification commands.
