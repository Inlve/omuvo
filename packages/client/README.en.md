# @omuvo/client

English · [简体中文](README.md)

`readWorkbench()` reads the current preference revision. `saveWorkbench({expectedRevision, state})` replaces preferences when the revision matches, and omitting `state` clears persisted preferences. These calls require their negotiated capabilities. If the save outcome is uncertain, re-read and compare the current state before the next decision. The SDK sends the save once and returns errors to the caller rather than issuing an operation receipt query or replay.

`startImage({sessionId, expectedRevision, text, pngBase64})` uses the same receipt and recovery behavior as `startTurn()`. Enable it only when the connection and selected Profile advertise `Turn.startImage`. The SDK neither resends an image nor substitutes a text turn on failure. See the [image contract](../contracts/v1/sessions.en.md#image-turns).

`continueAfterUnknown({sessionId, expectedRevision, previousTurnId, text})` submits new text after explicit confirmation. Clients enable it only when both the connection and Profile support it, and bind confirmation to the previous turn ID and session revision. This method uses the turn receipt flow. An uncertain result triggers read-only checks of the original receipt.

The SDK requests `Agent.profiles` metadata in the handshake. A Runtime that supports it provides a `profiles` list on the ready connection state and refreshes the list on reconnect. Clients can pass a `profileId` when creating a session. Later operations use the session ID.

The SDK also requests `Agent.profileStatus`. A supporting Runtime returns profile availability, capabilities granted on this connection, and history availability. The SDK publishes updates through `watchState` after hello and session listing. History failures accumulate across pages of a listing and reset on a successful fresh list. Legacy connections keep the existing metadata and connection-wide capabilities. A profile status describes available actions and the Runtime still authorizes each request when it executes.

The Web app and Electron renderer use this SDK to connect to the Rust Runtime. It opens a same-origin WebSocket at /v1 using the browser's authenticated session cookie. It validates v1 control messages with @omuvo/protocol/v1 and enables only negotiated methods. See the [session contract](../contracts/v1/sessions.en.md) and [local transport](../contracts/v1/transport.en.md).

Create a RuntimeClient, watch its connection state, and call connect(). Subscribe with a session ID and a listener. Release the listener when its view is removed and call close() at application shutdown. The last listener releases its server subscription. On reconnect, the SDK negotiates again and reestablishes each subscription from its last applied cursor. It applies each event as one update and requests recovery when sequence, epoch, or projection checks fail. Views may display the previous snapshot during recovery and should wait for both connection and subscription readiness before enabling writes.

During rapid session switches, pending subscriptions and unsubscriptions count toward the eight slots per connection. A late success for a removed view triggers unsubscribe by subscription ID. A late definite rejection releases the slot. The SDK waits at most one additional request timeout for that reply. If the outcome remains uncertain, it reconnects and resumes the views that still need a subscription.

The SDK requests `Session.activity` in the handshake. Supporting Runtimes supply an activity snapshot and push subsequent changes. The SDK publishes activity through `watchState`, clears old activity on disconnect, and adopts the new snapshot on reconnect. Older Runtimes continue to provide session subscriptions and details.

Use `history(sessionId, beforeItemId)` when `Session.history` is negotiated and the selected Profile supports it. The SDK verifies the returned session and anchor match the request. It returns the page separately from the live subscription, so callers can discard it on a view change and search only loaded content. See the [history contract](../contracts/v1/sessions.en.md#older-history).

Session creation, turn start and stop, and interaction responses return an operation receipt once the Runtime accepts the action. Explicit rejections such as resource_exhausted are returned directly. On an uncertain outcome, including unavailable and internal_error, the SDK queries the original operation ID without repeating the write. An inconclusive lookup reports outcome_unknown with the original operation ID. Keep the draft until the start receipt confirms success. The SDK stores subscriptions, history projections, and pending request state in memory.

Call `inspect(profileId)` on explicit request to read the selected Profile's advertised policy and model options. The SDK checks the returned Profile ID and requires negotiated inspection support before sending model or effort overrides. The Runtime still checks whether the Profile and current turn can use the choices.

Session subscriptions request the `Session.model` projection by default. Read the optional native session setting and Agent-reported model from the applied snapshot or changes. Older runtimes can omit them without changing how callers subscribe.

Run pnpm --filter @omuvo/client test for deterministic transport fault tests and pnpm --filter @omuvo/client typecheck for the browser SDK's TypeScript checks.
