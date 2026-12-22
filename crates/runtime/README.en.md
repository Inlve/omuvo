# omuvo-runtime

[简体中文](README.md) · English

The Runtime is responsible for sessions, agent profiles, approvals, subscriptions, and harness adaptation. Its protocol boundary is specified in the [v1 session contract](../../packages/contracts/v1/sessions.en.md).

Connection negotiation intersects actions supported by the [Agent profile](../agent-core/README.en.md) with connection permissions. The Runtime verifies profile ownership and session state when accepting writes and checks resumption separately when it needs to load a session. The state database records the profile ID and Agent kind. Older databases with history or receipts belong to the default Codex profile and retain their session IDs.

The Rust Runtime uses one local Codex `app-server` process for the configured profile. Opening history reads the native record. Turning a draft into a task reserves the session's sole write slot, checks its current revision and workspace, and then resumes the native session when needed. An idle write lease expires after one minute or when the idle lease budget is reached. The Runtime waits for confirmed native unload before resuming the same session. It also reserves a separate budget of 16 empty sessions because Codex may keep them only in memory before their first turn. This preserves drafts and leaves the remaining projection cache available for history.

Responses and session events share one bounded queue per authenticated connection. A subscription joins the authority's snapshot and event sequence atomically. A returning client can replay up to 64 recent changes with a cursor scoped to its principal, session, and receipt visibility. A change of visibility, cursor expiry, Runtime restart, or projection eviction triggers a new snapshot. Closing a client releases observation resources independently of the native turn.

Receipts remain queryable for 24 hours. The ledger retains principal and operation IDs after expiry to prevent duplicate execution. Each database holds up to 65,536 operation IDs including expired entries. At capacity, existing queries remain available within their retention window and new operations return `resource_exhausted`. Safe rotation is pending. Never delete the ledger to retry an operation with an unknown outcome.

The private state directory contains the SQLite operation ledger, native-to-public identity mappings, workspace bindings, and cursor authentication key. The Runtime records acceptance and dispatch before native actions, reports interrupted unconfirmed operations as `outcomeUnknown`, and keeps their IDs reserved across restart. Native conversation history remains with Codex. A native turn without verifiable completion continues to block new writes after restart. Runtime has one configured workspace root and one Codex profile in this phase. See the [development guide](../../docs/development.md) for startup and verification commands.
