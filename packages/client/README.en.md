# @omuvo/client

English · [简体中文](README.md)

The Web app and Electron renderer use this SDK to connect to the Rust Runtime. It opens a same-origin WebSocket at /v1 using the browser's authenticated session cookie. It validates v1 control messages with @omuvo/protocol/v1 and enables only negotiated methods. See the [session contract](../contracts/v1/sessions.en.md) and [local transport](../contracts/v1/transport.en.md).

Create a RuntimeClient, watch its connection state, and call connect(). Subscribe with a session ID and a listener. Release the listener when its view is removed and call close() at application shutdown. The last listener releases its server subscription. On reconnect, the SDK negotiates again and reestablishes each subscription from its last applied cursor. It applies each event as one update and requests recovery when sequence, epoch, or projection checks fail. Views may display the previous snapshot during recovery and should wait for both connection and subscription readiness before enabling writes.

If a view closes while its subscription request is outstanding, the SDK releases a late success by its subscription ID. It waits at most one additional request timeout for that reply. If the result is still missing, it reconnects to release the connection's resources and resumes the remaining views.

Session creation, turn start and stop, and interaction responses return an operation receipt once the Runtime accepts the action. Explicit rejections such as resource_exhausted are returned directly. On an uncertain outcome, including unavailable and internal_error, the SDK queries the original operation ID without repeating the write. An inconclusive lookup reports outcome_unknown with the original operation ID. Keep the draft until the start receipt confirms success. The SDK stores subscriptions, history projections, and pending request state in memory.

Run pnpm --filter @omuvo/client test for deterministic transport fault tests and pnpm --filter @omuvo/client typecheck for the browser SDK's TypeScript checks.
