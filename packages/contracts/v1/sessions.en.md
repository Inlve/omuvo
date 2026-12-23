# v1 session behavior contract

English · [简体中文](sessions.md)

This contract is under design review. See the [common contract](core.en.md) for envelopes, error categories, and operation verification. See the [local session API](../conversations.en.md) for the current interface.

## Sessions and sources of truth

- A session is bound to one Agent Profile. The Runtime owns session command acceptance, active turns, pending interactions, and live projections. The native Harness is authoritative for persisted history. The execution environment maintains workspace identity and file revisions, and the Runtime uses the bound workspace. Clients retain only views and drafts.
- The Runtime maintains a stable mapping between its sessions and native records. Lists, history, live subscriptions, and reconnection all return the same `sessionId` from the same authorized Runtime. Clients cannot pass native IDs, configuration directories, or accounts as operation targets. The session list combines native capabilities within current authorization with new sessions known to the Runtime. Pagination cursors apply only to the current filters.
- A session may have no project or Git repository. Creation uses the bound Profile's configuration and available workspace. Before resuming an existing session, verify its workspace, Agent Profile, and native session ownership. If the workspace is missing, redirects, or its permissions cannot be verified, return a specific reason. Preserve drafts and readable history. Reads and previews require no native write lock.
- Turns, subscriptions, and interactions have separate identities. Closing a window, switching sessions, or unsubscribing releases only observation resources. The Runtime may reclaim an idle native host lease. Observer counts do not affect active turns, pending interactions, or ongoing side effects. The same native session cannot resume until lease release is confirmed.

## Methods and state transitions

In the table below, `?` allows omission. An explicit `null` is always rejected. Fields ending in `Id`, plus `epoch`, `cursor`, and `revision`, are opaque nonempty strings. UTC timestamps follow the common contract's `YYYY-MM-DDTHH:mm:ss.sssZ` format. The sequence number `seq` is a canonical decimal uint64 string. The page size `limit` is a positive JSON-safe integer no greater than the advertised runtime limit. If omitted, the Runtime chooses the value. Clients disable unsupported or unverified native capabilities, and the Runtime checks them when accepting a request.

A Runtime declaration that a session method is available applies to that method on the current connection. The Runtime still verifies the native adapter capabilities of the specific Agent Profile. Discovery of pagination limits remains to be designed.

| Method                      | Parameters and result                                                                                                          | Behavior                                                                                                                                                                                                                                                                                                     |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `Session.list`              | `{cursor?, archived?, limit?}` → `{sessions: SessionSummary[], nextCursor?, profileStatus?}`                                   | Read-only pagination. The boolean `archived` defaults to `false`. Merge duplicates by `sessionId`. A cursor is bound to its filters and current visibility scope. Native history changes between pages may affect results                                                                                    |
| `Session.create`            | `{profileId?, workspaceId?}` → operation receipt with resource identity `{sessionId}`                                          | Omitted Profile and workspace use Runtime-configured defaults. Only candidates with matching configuration semantics can be defaults. Reserve a Runtime session ID on acceptance. List the session only after confirming native creation and persisting the mapping                                          |
| `Session.subscribe`         | `{sessionId, cursor?}` → `{subscriptionId, epoch, seq, cursor, view}`                                                          | The view is `{kind: "snapshot", snapshot: SessionSnapshot, resetReason?}` or `{kind: "resume"}`. Authorize first, then join the current projection and later events at an atomic boundary. Repeated subscriptions have independent observation resources subject to per-connection and per-principal budgets |
| `Session.unsubscribe`       | `{subscriptionId}` → `{subscriptionId, closed: true}`                                                                          | Unsubscribing is scoped to the currently authorized principal and connection. Released and inaccessible subscriptions are both unreachable. Acknowledge both identically and leave other subscriptions unaffected                                                                                            |
| `Session.history`           | `{sessionId, beforeItemId}` → `{sessionId, beforeItemId, timeline: Timeline}`                                                  | Optional read-only method. Returns the accessible page immediately before the anchor.                                                                                                                                                                                                                        |
| `Turn.startImage`           | `{sessionId, expectedRevision, text, pngBase64}` → same receipt as `Turn.start`                                                | Optional start with one PNG image.                                                                                                                                                                                                                                                                           |
| `Turn.start`                | `{sessionId, expectedRevision, text}` → operation receipt with resource identity `{sessionId, turnId}`                         | The `text` contains non-whitespace and stays within the UTF-8 byte budget. Atomically check the session write revision and active turn and reserve the only start slot. Verify native resume and workspace, then dispatch the native start                                                                   |
| `Turn.continueAfterUnknown` | `{sessionId, previousTurnId, expectedRevision, text}` → same receipt as `Turn.start`                                           | Optional. After explicit confirmation, send new text in a session with an unresolved turn.                                                                                                                                                                                                                   |
| `Turn.stop`                 | `{sessionId, turnId}` → operation receipt with resource identity `{sessionId, turnId}`                                         | Applies only to the specified active turn. Report request acceptance and execution stopping separately                                                                                                                                                                                                       |
| `Interaction.respond`       | `{sessionId, turnId, interactionId, response}` → operation receipt with resource identity `{sessionId, turnId, interactionId}` | The response is `{kind: "approval", decision}` or `{kind: "input", answers}`. Only the first valid decision consumes the current interaction. Dispatch with an unknown outcome is never retried automatically                                                                                                |

On a connection that requested `Agent.profileStatus`, a successful list may include updated [Profile status](core.en.md#protocolhello). If one history source fails, the page can include sessions from healthy sources and set `historyUnavailable` for the affected Profile. Clients use this field to distinguish an incomplete page from an empty history and can request a fresh list to retry.

`Session.create`, `Turn.start`, `Turn.startImage`, `Turn.continueAfterUnknown`, `Turn.stop`, and `Interaction.respond` carry `operationId` in the request envelope. They share the [operation receipt and Operation.get lifecycle](core.en.md). The resource identities listed in the table are assigned when the operation is accepted and appear in `result.details` on each receipt. They remain stable across queries. Subscription and unsubscription lifecycles are confined to the connection.

Each write operation has its own criteria for `succeeded`.

- `Session.create` confirms native creation and durably binds the record to the reserved `sessionId`.
- `Turn.start` confirms that the native endpoint started the turn and maps the native turn to `turnId`. The turn can still subsequently fail, stop, or complete. `Turn.startImage` and `Turn.continueAfterUnknown` use the same success criteria as `Turn.start`.
- `Turn.stop` confirms that the turn has stopped or that it was withdrawn before dispatch. If the native turn completes normally before the stop takes effect, the operation is `failed` with domain reason `turn_already_completed`, and the turn remains `completed`.
- `Interaction.respond` confirms that the native endpoint consumed the decision or answer. If the local write succeeded but native evidence is missing, keep checking state. If a disconnection ultimately prevents confirmation, report `outcomeUnknown`. The turn and execution results separately report whether subsequent tools authorized by an approval succeeded.

The initial `Session.subscribe` request returns a snapshot. When resuming from a valid cursor, the receipt's `seq` and `cursor` identify the applied starting point. The server replays from the following event. For a parseable, authorized cursor, return a snapshot when the retention window has expired, the authority epoch changed, or the view changed. Set `resetReason` to `cursor_expired`, `epoch_changed`, or `view_changed` as applicable. For a malformed cursor or a resource scope mismatch, use `invalid_cursor` without consulting the target's history.

Use the session write revision `revision` from the current authorized projection as `expectedRevision`. It changes when state affecting turn starts changes, such as turn ownership, bound environment, or effective session policy. Appending output or connecting other observers does not require a revision change. A request using an outdated revision needs reconfirmation against a new projection. A revision is opaque and scoped to its session. The client only echoes it back.

The turn `status` is `starting`, `running`, `stopping`, `completed`, `stopped`, `failed`, or `unknown`. Pending interactions express when the Runtime is awaiting a user response. The Runtime holds a start slot for at most one turn at a time. A starting turn already has a `turnId`. If a valid stop arrives during startup, prevent any start that has yet to be dispatched, or request a stop for that specific turn once its native identity is known. Until the stop is confirmed, continue receiving and checking native events. Normal completion may occur before the stop takes effect. If a receipt is lost or the process exits, confirm the dispatch boundary before marking failure, stop, or an unknown outcome. When the outcome is unknown, retain the original turn and keep writes blocked until native state is verified or explicitly resolved. If an external application holds the native write lock, report the session as occupied and preserve the client draft.

The initial approval `decision` is `acceptOnce`, `decline`, or `cancel` and must be present in the interaction's `allowedDecisions`. For a regular question, `answers` is `[{questionId, values: string[]}]` with exactly one answer per question. Reject undefined question IDs, empty values, repeated options, and answers incompatible with the question mode. Use responses only for the original intent, and omit answers from interaction-close events. Sensitive answers are unsupported in the initial version. On acceptance, the Runtime retrieves the current principal's authorization and checks interaction ownership, the turn, pending status, and exact intent. The request becomes invalid when the native request ends, its acceptance period expires, the turn closes, or authorization is revoked. The same request cannot be approved twice. Reject decisions unsupported by native capabilities, unrecognized decisions, and new unknown permission fields.

### Continue after an unknown turn

The client negotiates `Turn.continueAfterUnknown` and `Operation.get`, then submits a new message after explicit user confirmation. The parameters are `{sessionId, previousTurnId, expectedRevision, text}`. `previousTurnId` and `expectedRevision` come from the same current authorized projection. The text must contain a non-whitespace character and fit within 8,192 UTF-8 bytes. This operation uses the current Profile and accepts text input.

The Runtime checks session write authorization, the expected revision, and the targeted unknown turn within the same admission boundary and excludes competing writes. It then applies the usual workspace and native resume checks. The receipt identifies the new `turnId`. The earlier turn and its receipt retain their unknown outcome. Clients require confirmation for each continuation, preserve the draft and refresh on conflict, and query the new receipt with `operationId` when delivery is uncertain.

A cached snapshot alone cannot authorize continuation. The latest native turn must match the original reservation and show a user message without tool activity. Confirm release of the managed process and check the current adapter generation. A changed history or an occupied session requires another review. Before dispatch, a preparation failure leaves the original reservation in place. Persist replacement of that reservation and the new dispatch status atomically.

### Native capability inspection

`Agent.inspect` is an optional read-only method. Send `{profileId}` only after negotiation. The result is `{profileId, policy, tools, mcp, skills, commands, models, modelStatus}`. The read describes the current integration for the requested Profile. It does not start a turn, create a receipt, or extend any authority. Tools, MCP and skills report what this integration exposes. `policy` is `read_only`, `ask_read` or `disabled`. `commands` contains discovered command identifiers and does not define an execution route.

Each model option is `{model, label, efforts, image}`. The list has at most 32 distinct model IDs. Each model advertises up to eight distinct effort IDs and whether it accepts image input. The list of command IDs has at most 32 distinct entries. IDs and labels in these lists are nonblank, contain no control characters and occupy at most 128 UTF-8 bytes each. `modelStatus` is `available`, `partial`, `unsupported` or `unavailable`. Unsupported or unavailable catalogs return an empty model list. Selectable options in a partial catalog are limited to those present in the reply.

On connections that negotiated `Agent.inspect`, `Turn.start` and `Turn.startImage` also accept optional `model` and `effort` fields. An explicit effort requires a model. The Runtime checks the exact model and effort against the current authorized Profile and validates image support for image turns before native dispatch. It rejects changed or unsupported choices. When both fields are omitted, the existing Profile behavior applies.

### Image turns

`Turn.startImage` follows the same checks for authorization, workspace, expected revision, active turn and native confirmation as `Turn.start`. It requires negotiation of both `Turn.startImage` and `Operation.get`, and the selected Profile must support image input. If unavailable, the user decides whether to send text separately.

The nonblank prompt is limited to 8,192 UTF-8 bytes. The `pngBase64` string is standard padded base64 with canonical pad bits and no whitespace, decoding to at most 32 KiB. It carries no URL or filename. The Runtime checks the PNG signature, IHDR and nonzero dimensions up to 2,048 × 2,048 before dispatch. The total control frame remains subject to the negotiated size limit.

The Runtime sends the image to the configured native Agent only for the chosen turn. Its timeline, operation receipt and logs omit the image body. The client discloses before sending that the native Agent may retain the image and its configured provider may receive it.

### Workbench continuity

`Workbench.read` with `{}` returns `{revision, state?}`. `Workbench.save` with `{expectedRevision, state?}` replaces the saved state only if the revision matches and returns the same result shape. Omit `state` to clear. Successful changes receive a fresh revision even after a clear. A mismatch returns `conflict` with `stale_revision`. These methods are optional, negotiated separately and limited to the authorized control context for the current Runtime workspace and principal. Neither request carries an `operationId`. After an uncertain save, read and compare the authoritative state before deciding what to do. Do not retry a stale replacement automatically.

The state contains workspace and project names, assignment references, layout options, reading positions, an optional last-session ID, and optional explicitly saved text drafts. Logical organization does not grant file access. The Runtime verifies current session visibility for references. The state contains no raw file paths, message history, images, memory notes, pending actions, queued messages, or credentials. Saving preferences is opt-in. Clients ask separately before saving drafts and disclose that saved drafts are local plaintext. Clearing removes saved state from the logical view.

The compact UTF-8 state object is at most 32 KiB. It may hold up to 32 workspaces, 128 projects total, 256 assignments, 64 reading positions and 16 drafts. Names and saved IDs are nonblank, at most 128 UTF-8 bytes and control-free. Workspace and project IDs are unique within their respective lists. Assignments, positions and drafts each allow one entry per session. An assignment refers to an existing workspace and any project belongs to that workspace. Each draft is bound to a session and uses a nonblank prompt of at most 8,192 bytes. Positions use a signed offset of at most 1,000,000 pixels in either direction. Sidebar width is 210–400 px and reading width is 540–960 px. Sidebar position is `left` or `right`, sort order is `recent` or `title`, and send shortcut is `enter` or `modifier-enter`.

### Domain errors

The common category appears in `error.code`. The domain reason appears in `error.details.reason`. Return these reason codes only if the caller is authorized to learn the target state. Report uncertain side effects through the operation receipt.

| Common category      | Domain reason                  | Meaning                                                                            |
| -------------------- | ------------------------------ | ---------------------------------------------------------------------------------- |
| `invalid_request`    | `invalid_cursor`               | Malformed cursor or a cursor outside the current query scope                       |
| `invalid_request`    | `invalid_answer`               | A structurally valid answer does not match the current question                    |
| `not_found`          | `session_missing`              | No native record exists for the session the caller is authorized to read           |
| `conflict`           | `stale_revision`               | The session revision used to start a turn has changed                              |
| `conflict`           | `session_busy`                 | The Runtime holds the turn slot or is waiting for native lease confirmation        |
| `conflict`           | `native_session_occupied`      | The native endpoint explicitly reports another client holds write access           |
| `conflict`           | `workspace_missing`            | The original workspace reference is currently unavailable                          |
| `conflict`           | `workspace_changed`            | The verified workspace differs from the session binding                            |
| `conflict`           | `stale_turn`                   | The target turn has ended or differs from the active turn                          |
| `conflict`           | `turn_already_completed`       | The turn completed normally before an accepted stop could take effect              |
| `conflict`           | `interaction_closed`           | The interaction has ended, was already consumed, or cannot be matched to this turn |
| `conflict`           | `interaction_expired`          | The interaction acceptance period expired                                          |
| `forbidden`          | `interaction_decision_denied`  | The decision exceeds current authorization or is disallowed for the interaction    |
| `unsupported_method` | `agent_capability_unavailable` | The adapter lacks or cannot verify the native capability required by the method    |
| `unavailable`        | `agent_unavailable`            | An otherwise supported native endpoint is unreachable                              |

## Background session activity

A connection that negotiates `Session.activity` receives `result.activity` in its hello response. The array is a snapshot of Runtime-cached sessions with turns under the same visibility rules as workspace-scoped subscriptions. Session IDs are unique. Obtaining the snapshot does not scan native history, start an Agent, or acquire a write lease.

Each `SessionActivity` contains `sessionId` and, for an existing activity entry, both `turnId` and `status`. The optional `attention` is `approval` or `input` and is valid only while the turn is `starting`, `running`, or `stopping`. When both kinds of interaction are open, approval takes precedence. Unknown or finished turns can still have activity entries without attention.

The Runtime sends ordered activity updates after hello on the same connection. Each event replaces that session's activity entry. An event with only `sessionId` in `data` removes the entry. A removal never appears in the initial snapshot. Reconnect replaces activity from the next hello. There is no activity cursor, sequence number, replay, or separate subscription. On overflow the Runtime closes the connection so the client can obtain a fresh snapshot. Full session subscriptions retain their existing format and recovery rules.

Activity carries only the session and turn IDs, status, and attention. It includes no conversation text, titles, Agent names, filesystem paths, or operation parameters.

```jsonl
{"kind":"event","event":"Session.activity","data":{"sessionId":"session-a","turnId":"turn-a","status":"running","attention":"approval"}}
{"kind":"event","event":"Session.activity","data":{"sessionId":"session-a"}}
```

## Projections and incremental updates

Snapshots use the following objects. Arrays follow the authoritative projection order, with empty arrays for empty collections. Omit `turn` when no turn has started. Keep the final state of the most recent turn so clients can determine its state after reconnecting.

| Type              | Fields                                                                                                                                                                                                                                                                                                                    |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `SessionSummary`  | `{sessionId, profileId, agentKind, title, archived, createdAt?, updatedAt?, workspaceId?, workspaceLabel?}`. The `agentKind` is a display string and does not participate in authorization. The first mapping is `"codex"`. The current viewer's authorization determines whether the working-directory label is provided |
| `SessionSnapshot` | `{session: SessionSummary, revision, turn?, interactions: Interaction[], timeline: Timeline}`                                                                                                                                                                                                                             |
| `Turn`            | `{turnId, status, failureCode?}`. Include `failureCode` only for a confirmed failure with a stable public error code                                                                                                                                                                                                      |
| `Timeline`        | `{items: TimelineItem[], earlier}`. The value of `earlier` is `"none"` if the window contains all known history, `"omitted"` if earlier records are known to exist, or `"unknown"` if native records cannot establish this                                                                                                |
| `Interaction`     | Shared fields are `{interactionId, turnId, kind, title, reason?, expiresAt?}`. Approvals add `{kind: "approval", allowedDecisions}`. Questions add `{kind: "input", questions: Question[]}`                                                                                                                               |
| `Question`        | `{questionId, prompt, mode, options?}`. Modes are `"free_text"`, `"single_choice"`, and `"multiple_choice"`. Choice modes have `options` of `[{value, label, description?}]` and submit selected option `value` fields. Free text submits one nonempty value                                                              |

Before publishing an interaction, the adapter binds the native action and decisions allowed by current authorization to an internal record. The published `title` and `reason` allow the interface to explain the intent. They are stored separately from native results, context credentials, and approval conditions.

Every timeline item has `{itemId, turnId, kind, status, truncated}`. The `status` is `"streaming"`, `"completed"`, `"failed"`, `"cancelled"`, or `"unknown"` when native state cannot be confirmed. A `truncated` flag indicates that some content was omitted due to a byte limit. Within its budget, the window takes the most recent visible items and reports omitted earlier items with `earlier`. Older clients continue to use the bounded subscription window.

| `kind`                                     | Additional fields                                                                                                                                                              |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `user` / `assistant` / `reasoning_summary` | `{text}`. Reasoning exposes only public Agent summaries                                                                                                                        |
| `plan`                                     | `{text, steps?}` with each step represented by `{text, status}`. A step status may be `"pending"`, `"running"`, `"completed"`, or `"unknown"`                                  |
| `tool`                                     | `{title, toolKind, text?, exitCode?}` with a normalized string for `toolKind`. Include an exit code only when the native endpoint provides a verifiable application exit value |
| `diff`                                     | `{text, pathLabel?}`. Include the path field only with current authorization                                                                                                   |
| `attachment`                               | `{label, mediaType?}`. The initial version displays a placeholder and never fetches a link automatically                                                                       |
| `unknown`                                  | `{label?}`. The adapter produces an item that can be safely shown as a placeholder                                                                                             |

The timeline window and live stream share stable item IDs. History and live projections should map the same native item identically. The window, item bodies, and incremental output each have UTF-8 byte budgets. Truncate only at Unicode scalar boundaries. When building a snapshot, reserve budget for the session, turn, and pending interactions before filling the timeline. If the minimum required state still exceeds the budget, return `resource_exhausted` and release the subscription. Pending approvals must never be silently removed. Treat Markdown, commands, tool output, diffs, and file references as untrusted display data.

### Agent-reported model

Clients can request the `Session.model` projection in hello alongside `Session.subscribe`. Only those clients receive the optional `session.configuredModel` (the native session setting) and `turn.reportedModel` (the model explicitly reported by the Agent for that turn) in session snapshots and changes. Existing session read checks still apply. Both are bounded identifiers of at most 128 bytes and are not included in session lists. Reading the projection does not trigger inference, catalog reads, native resume, or writes. A change in projection forces a new snapshot; old clients keep the same wire shape.

Missing fields mean the Agent did not supply usable evidence. A requested override, a catalog default, or a different turn's model is not proof of what the current turn used. Native history can restore evidence after restart if the Agent records it. A gateway can translate aliases or route elsewhere, so the reported identifier does not attest to the backend model. The projection grants no permission to change models.

### Older history

`Session.history` must be negotiated and use the same session visibility policy as `Session.subscribe`. It uses the current authorized Profile and session binding. It creates no subscription, operation receipt, or writer lease, and makes no change to the live projection. Requests omit `operationId`.

Send the oldest loaded `itemId` as `beforeItemId`. The result echoes both fields and returns the immediately preceding items in chronological order, exclusive of the anchor. Item IDs are unique within a page. Each page has at most 32 items, and its compact UTF-8 JSON item array is at most 28 KiB. If the authorized history cannot resolve the anchor, return `conflict` with reason `stale_revision`. A caller can refresh its live snapshot before trying a new anchor.

The marker `none` means the start is verified, `omitted` means earlier items are known to exist, and `unknown` means coverage before this page cannot be determined. An empty page means the source cannot supply more items before this anchor, including when coverage is incomplete. Native retention and projection limits can reduce coverage and truncate text. An earlier page can change as the native source changes. Clients should scope search to loaded items and keep pages separate from the live snapshot's sequence and cursor.

### Live timeline events

`Session.changed` uses `{kind: "event", event: "Session.changed", subscriptionId, epoch, seq, cursor, data: {sessionId, changes}}`. Each event represents one atomic commit. The `changes` field is a nonempty array of the known variants below. The commit cursor covers the entire array. Apply the changes in order or reject the array as a whole.

| `changes[].kind`     | Additional fields and projection effect                                                                                                                                                                                                                                             |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `session_updated`    | `{session: SessionSummary, revision}`. Replace the summary and write revision                                                                                                                                                                                                       |
| `turn_set`           | `{turn: Turn, revision}`. Replace the current turn and write revision                                                                                                                                                                                                               |
| `item_upserted`      | `{item: TimelineItem}`. Replace by `itemId` in place, or append a previously absent item to the end of the window                                                                                                                                                                   |
| `item_text_appended` | `{itemId, text, truncated}`. Append to a known item with a text field, then update its truncation flag. Resynchronize if the item is missing                                                                                                                                        |
| `timeline_trimmed`   | `{itemIds: string[], earlier}`. Remove items moved outside the current window and update its history coverage marker. The native layer controls on-disk history retention                                                                                                           |
| `interaction_opened` | `{interaction: Interaction}`. Add a pending interaction to the current turn                                                                                                                                                                                                         |
| `interaction_closed` | `{interactionId, outcome, operationId?}`. Remove from the pending set. The reason is `"responded"`, `"expired"`, `"withdrawn"`, or `"unknown"`. The `responded` outcome means the native request was handled. Later business effects are reported by the turn or execution endpoint |

When closure is associated with an accepted `Interaction.respond`, both live and replay projections include `operationId` only for subscribers belonging to the same verified principal that initiated the operation and currently authorized to query it via `Operation.get`. Other principals and subscribers whose query authorization is missing, revoked, or expired receive only the closure state currently permitted to them. Events always omit the approval decision and answers.

Sequence numbers count events. Command responses do not need to increment them. Unpublished changes to the same item may be coalesced within bounds. Approvals and stop signals do not need to wait for a large output batch.

- A subscription snapshot's `seq` identifies the last event incorporated into the projection. The next event must be contiguous. Resumption starts just after the cursor the client has applied. The server joins snapshots, replay, and live subscriptions at the same authoritative commit point. Cursor validation is bound to the session, epoch, projection view, and authorization scope.
- The client applies events only in the current session and subscription using `epoch` and contiguous `seq`. It deduplicates already applied events. Compare canonical decimal strings at arbitrary precision. Never compare sequence numbers using JS `Number`. Advance the cursor only after atomic application succeeds. Late events from an old connection and unauthorized messages cannot change the current view.
- If the Runtime changes the stream's authority epoch, the cursor expires, or a gap is encountered, resynchronize from the authority. The client must never skip missing changes by applying a newer sequence number. Any necessary early-arrival buffer has byte, item, and time limits. A subscription-level high-water mark identifies an undelivered final event. Its carrier message remains to be designed and is separate from `Protocol.hello`. Compare high-water marks only within the same session, authority epoch, and projection view. After buffer overflow, a snapshot in that scope that falls below the observed high-water mark cannot resolve the gap. On an authority epoch or projection view change, rebuild the projection from an authorized new snapshot and discard the old scope's high-water mark.
- Display unrecognized presentation items as unknown types while preserving their space and sequence numbers. For an unknown event that could affect a state transition or authorization, stop applying events and explicitly require an upgrade or resynchronization. Never advance the cursor silently. If resynchronization returns the same unrecognized state, report a compatibility error to avoid a resynchronization loop.

### Message examples

A user opens a running session in read-only mode.

```json
{
  "kind": "request",
  "requestId": "request-1",
  "method": "Session.subscribe",
  "params": { "sessionId": "session-a" }
}
```

```json
{
  "kind": "response",
  "requestId": "request-1",
  "result": {
    "subscriptionId": "subscription-1",
    "epoch": "epoch-a",
    "seq": "31",
    "cursor": "cursor-31",
    "view": {
      "kind": "snapshot",
      "snapshot": {
        "session": {
          "sessionId": "session-a",
          "profileId": "profile-a",
          "agentKind": "codex",
          "title": "实验会话",
          "archived": false
        },
        "revision": "revision-a",
        "turn": { "turnId": "turn-2", "status": "running" },
        "interactions": [],
        "timeline": {
          "earlier": "none",
          "items": [
            {
              "itemId": "item-7",
              "turnId": "turn-2",
              "kind": "assistant",
              "status": "streaming",
              "truncated": false,
              "text": "验证结果"
            }
          ]
        }
      }
    }
  }
}
```

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "32",
  "cursor": "cursor-32",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "item_text_appended",
        "itemId": "item-7",
        "text": "已就绪。",
        "truncated": false
      }
    ]
  }
}
```

The current turn requests one-time approval. The Runtime publishes a pending interaction. The user responds and the Runtime returns a durable acceptance receipt.

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "33",
  "cursor": "cursor-33",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "interaction_opened",
        "interaction": {
          "kind": "approval",
          "interactionId": "interaction-4",
          "turnId": "turn-2",
          "title": "允许执行本次命令？",
          "allowedDecisions": ["acceptOnce", "decline", "cancel"]
        }
      }
    ]
  }
}
```

```json
{
  "kind": "request",
  "requestId": "request-2",
  "method": "Interaction.respond",
  "operationId": "operation-1",
  "params": {
    "sessionId": "session-a",
    "turnId": "turn-2",
    "interactionId": "interaction-4",
    "response": { "kind": "approval", "decision": "decline" }
  }
}
```

```json
{
  "kind": "response",
  "requestId": "request-2",
  "result": {
    "operationId": "operation-1",
    "status": "accepted",
    "queryUntil": "2026-12-22T18:00:00.000Z",
    "details": {
      "sessionId": "session-a",
      "turnId": "turn-2",
      "interactionId": "interaction-4"
    }
  }
}
```

Once the Runtime confirms that the native request was handled, it projects the closure event to subscribers of the same principal who can query that operation. The subscriber can take the operation ID from the event and query its result via `Operation.get`.

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "34",
  "cursor": "cursor-34",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "interaction_closed",
        "interactionId": "interaction-4",
        "outcome": "responded",
        "operationId": "operation-1"
      }
    ]
  }
}
```

The target turn has already ended. A late stop request is rejected without accepting an operation.

```json
{
  "kind": "request",
  "requestId": "request-3",
  "method": "Turn.stop",
  "operationId": "operation-2",
  "params": { "sessionId": "session-a", "turnId": "turn-1" }
}
```

```json
{
  "kind": "response",
  "requestId": "request-3",
  "error": { "code": "conflict", "details": { "reason": "stale_turn" } }
}
```

## Permissions and recovery

- The Runtime uses verified device and principal authorization to determine visible sessions, write permissions, and native calls. When the same principal switches between authorized clients, use the Runtime's still-effective session configuration and permissions. Switching clients leaves the original request's approval scope intact. Each device has its own grants and revocation state. The execution endpoint remains responsible for independent workspace resource decisions.
- Before checking an existing operation result, validate current identity, resource authorization, and validity period. The same operation ID and intent retrieves the result. A different intent conflicts. Check the write revision, active turn, and whether an interaction can be consumed only on first acceptance, so queries do not interpret an accepted operation's own state changes as failure. When distinct operations race from two clients, the Runtime atomically accepts one. The adapter must still verify the native write lock. Resend the same request only when the authority confirms it was not dispatched and permits retry with the original ID.
- After switching clients, if the closure event is outside the replay window, the recovered snapshot provides only current authorized state. A missing pending interaction cannot establish a decision or operation outcome, and the snapshot does not supply the closure event's `operationId`. A client that already holds the original operation ID may call `Operation.get` within its current authorization and query period. Otherwise, show current state and that the result cannot be confirmed. Do not automatically resend a response based on the snapshot.
- While the Runtime and native process are running, a client can resume observing the original turn. On Runtime restart, reconstruct from native history and verifiable durable state. For dispatched actions that cannot be confirmed, report an unknown outcome. Process liveness, an old PID, or a local acceptance record alone cannot establish that a native invocation completed. The initial recovery scope excludes migrating the working directory or native process.
- Routine diagnostics retain sanitized local metadata only. Session content, answers, command arguments, verbatim native errors, and credentials stay out of ordinary logs. Handle session content according to native persistence and the product's explicit local retention policy. Revocation closes affected subscriptions and denies further control. Independent runtime policy determines whether an existing task should stop.
