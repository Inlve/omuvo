# omuvo internal protocol v1 · Common contract

English · [简体中文](core.md)

This is a design draft. The methods and fields described here are under engineering review and have yet to be implemented or released.

## Boundaries

The interaction layer, Runtime, and Worker use the same logical request, response, and event semantics. Local IPC and remote connections handle authentication, framing, connection maintenance, and error mapping for their respective transports. The Runtime that owns the session makes decisions about sessions, turns, and approvals. The Worker makes decisions about working directories, tool execution, credential use, and actual resource limits. The adapter maps existing native Agent configuration, session ownership, and write locks. The interaction layer presents operation intent and displays state. These boundaries also apply when all three layers run on the same host.

The common protocol uses strict JSON encoding. The transport DTOs and method definitions in the Rust protocol crate are the single editable source for fields and types and generate TypeScript and JSON Schema. Domain types, persistence structures, device credentials, and raw Codex payloads stay within their respective boundaries.

## Messages and handshake

| Logical message      | Required fields                                                                     | Method-specific requirements                                                                                                                  |
| -------------------- | ----------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Request              | `kind: "request"`, `requestId`, `method`, `params` object                           | Requests with side effects require an `operationId` in the envelope. Each method defines its target and concurrency preconditions in `params` |
| Success response     | `kind: "response"`, original `requestId`, `result` object                           | For requests with side effects, `result` is an operation object                                                                               |
| Error response       | `kind: "response"`, original `requestId`, `error` object                            | `error.code` is required. The response may include `error.message` with sanitized context and structured `error.details` specific to the code |
| Session stream event | `kind: "event"`, `event`, `subscriptionId`, `epoch`, `seq`, `cursor`, `data` object | See the [session contract](sessions.en.md) for ordering and recovery                                                                          |

Each send attempt uses its own nonempty string `requestId`. A response contains exactly one of `result` or `error`. A malformed frame from which a valid `requestId` cannot be safely read cannot produce a correlated response. In that case the transport ends the request or connection. The transport may map logical fields to paths, headers, or frame metadata while preserving their semantics. When the same target appears in multiple locations, the values must agree. Otherwise the receiver returns `invalid_request`.

### Protocol.hello

- `params.supportedVersions` is a nonempty array of unique protocol version strings. This draft uses `"1"`. `params.requestedCapabilities` is a possibly empty array of unique fully qualified method names. Versions and fully qualified method names are case-sensitive, as in `Turn.stop` and `Operation.get`. `Protocol.hello` is the pre-negotiation entry point. Request and enable every other method individually. Support for a version or another method in the same domain never enables a method implicitly.
- `result.version` is the common version selected by the server. `result.capabilities` is a subset of the requested fully qualified method names enabled in the selected version, with no duplicates. The server includes a write method only when the client requests both that method and `Operation.get` and the server can enable both in the selected version. If `Operation.get` is absent, the returned list excludes all write methods. Calls to disabled methods return `unsupported_method` before domain handling. Enabled methods still require authorization on every request.
- `result.limits.maxControlMessageBytes` is the receiving side's maximum uncompressed control JSON size in UTF-8 bytes, expressed as a positive safe integer.
- A client can include the `Agent.profiles` marker in `requestedCapabilities` to request optional `result.profiles` metadata. The marker is outside the set of callable methods and the response capability list. Older servers may omit the metadata. Servers only include it in response to the marker. If present, the list is nonempty and each entry has a unique `profileId`, a nonempty `agentKind`, and a nonempty display `label`. The first entry is the default for new sessions. A client can select a profile with `Session.create`. A session already bound to a profile keeps that binding. The metadata describes configured profiles and does not grant access to any operation.
- The independent `Agent.profileStatus` marker requests optional `profileStatus: ProfileStatus[]` in the handshake and subsequent [session-list results](sessions.en.md). Servers only emit this field on connections that request the marker. Older servers may omit it. Like `Agent.profiles`, the marker is neither a callable method nor an entry in the response capability list.
- The `Session.activity` marker requests an optional `activity: SessionActivity[]` snapshot and subsequent [background activity events](sessions.en.md#background-session-activity). It requires both `Session.list` and `Session.subscribe` to be enabled. A present empty array enables activity with no initial entries. Omission means the connection has no activity feed. The marker does not appear in `result.capabilities`.
- The request carries no identity, authorization, or `operationId`. Lack of a common version returns `incompatible_version`. Lack of a valid connection identity returns `unauthenticated`. Business calls before negotiation return `handshake_required`. A second handshake within the same negotiated context returns `conflict`. Changing versions requires a new context.

```jsonl
{"kind":"request","requestId":"req-1","method":"Protocol.hello","params":{"supportedVersions":["1"],"requestedCapabilities":["Turn.stop","Operation.get"]}}
{"kind":"response","requestId":"req-1","result":{"version":"1","capabilities":["Turn.stop","Operation.get"],"limits":{"maxControlMessageBytes":65536}}}
```

These are two independent JSON messages. The byte limit illustrates the response shape. The handshake itself is subject to the transport's pre-negotiation limit.

A `ProfileStatus` contains `profileId`, `agentKind`, `label`, `available`, `capabilities`, and `historyUnavailable`. Its type and label must contain at least one non-whitespace character. An empty array is valid. Each Profile ID appears at most once. Per-Profile capabilities are a duplicate-free subset of the negotiated methods supported by that Profile. Any write method requires `Operation.get` in the same Profile's list. An unavailable Profile advertises an empty capability list and preserves its identity. `historyUnavailable` reports a source's inability to provide history for the current view when known. An available Profile can still fail a history read. This metadata supports discovery. Authority and current state are checked again for each request.

The server can complete the version handshake when the client requests only `Turn.stop`. A later call to the disabled `Turn.stop` is rejected before domain handling.

```jsonl
{"kind":"request","requestId":"req-no-query","method":"Protocol.hello","params":{"supportedVersions":["1"],"requestedCapabilities":["Turn.stop"]}}
{"kind":"response","requestId":"req-no-query","result":{"version":"1","capabilities":[],"limits":{"maxControlMessageBytes":65536}}}
{"kind":"request","requestId":"req-stop-unavailable","method":"Turn.stop","operationId":"op-unavailable","params":{"sessionId":"session-a","turnId":"turn-a"}}
{"kind":"response","requestId":"req-stop-unavailable","error":{"code":"unsupported_method"}}
```

A receiver that supports only version `"1"` explicitly rejects the following request and leaves the connection context unnegotiated.

```jsonl
{"kind":"request","requestId":"req-unsupported","method":"Protocol.hello","params":{"supportedVersions":["2"],"requestedCapabilities":[]}}
{"kind":"response","requestId":"req-unsupported","error":{"code":"incompatible_version"}}
```

Authenticated connections negotiate a version and the capabilities both sides need before sending business requests. The handshake yields at least the selected version, the capabilities accepted by the peer, and message size constraints. Reconnects require fresh negotiation. If the transport uses multiple short-lived connections, every business request must be associated with negotiation and identity contexts that remain valid. The selected version and capabilities belong to the connection or access session. A client must not switch versions temporarily within that context. Renegotiation or explicit rejection reflects changes to capabilities or authorization-related state.

| Stable error category                         | Meaning and how the caller should respond                                                                                            |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `invalid_request`                             | The format, value, or prerequisite is invalid or missing. Correct the input                                                          |
| `handshake_required`                          | Complete the handshake first                                                                                                         |
| `incompatible_version` / `unsupported_method` | Negotiation failed or the method is unavailable. No execution occurs                                                                 |
| `unauthenticated` / `forbidden`               | The identity is invalid or authorization is insufficient. Refresh the authorization context                                          |
| `not_found`                                   | The object eligible for lookup does not exist. Responses must not differ in ways that reveal the existence of an unauthorized object |
| `conflict`                                    | The same operation ID was used with different intent, or a domain precondition failed. Check the current state first                 |
| `resource_exhausted`                          | The budget was exceeded. If side-effect acceptance has begun, use operation status to determine the result                           |
| `unavailable`                                 | Temporarily unavailable. For writes, query the status of the original operation first                                                |
| `internal_error`                              | Unknown internal error. Return only sanitized information. For writes, query the status of the original operation first              |
| `operation_expired`                           | The receipt is past its query deadline. Still block reuse of the same ID and prohibit automatic resends                              |

Domains may define more specific errors, such as a busy session, native ownership conflict, or expired authorization precondition. Machine-readable detail codes must remain stable. An unknown outcome is an operation status. A successful business response to a query may still report an unknown outcome.

## Request validation

- JSON uses UTF-8. Root objects, members, enums, and integers in control messages follow the method definitions. Reject invalid UTF-8, unpaired surrogates, duplicate keys including escaped equivalents, wrong shapes, trailing data, and oversized messages. Validate the raw bytes for ambiguity before domain handling. Represent structures as objects and enums as defined strings. Entry points with side effects reject unknown fields, methods, or enum values.
- Specify missing values, null, zero, and empty strings separately. For exact integers that must cover 64 bits, use canonical decimal strings and validate the range on receipt. Return IDs and opaque cursors as strings. Never derive authorization from parser defaults or treat a client-supplied identifier as an identity claim.
- A request and its response correlate a single send attempt. Deduplicate side effects by business operation ID. Deliver events only through authorized subscriptions. Domain contracts separately define reconnect behavior.
- Common errors carry a stable machine-readable code and an optional sanitized summary. The logical layer defines error categories. The transport maps them to HTTP statuses, IPC closure, and similar outcomes. Timeouts, disconnects, matching error names, and recovered connections cannot establish that an operation did not execute.

## Identity and authorization

Establishing a connection binds a verified principal, device, and source of effective authorization. The receiver makes another decision based on the method, target, and current policy. The protocol handshake validates version and capabilities, and every supported capability still requires authorization on each request. Authorization is revocable, and established subscriptions remain subject to current authorization. After revocation, reject new commands and release streams that are no longer authorized. A separate policy governs whether to stop an existing task. Reconnection or switching to an equally authorized interface preserves the current Runtime configuration and task authorization. Delegation to the Worker must be scoped to the target, turn, and actual action and checked again before any effect. An existing approval applies only to its original intent. Authorization changes or expired approvals fail closed.

## Side effects and uncertain outcomes

Every accepted write returns `{operationId, status, queryUntil, ...}`. The server sets `queryUntil` to a UTC timestamp in `YYYY-MM-DDTHH:mm:ss.sssZ` format. Method-specific `details` may carry identifiers or results for the action. A failed operation must include the applicable `error` structure inside the operation object to represent the outcome of an accepted operation. When the server declines to accept a request, it returns an `error` in the response envelope with no new operation object.

| `status`         | Meaning                                                                                                                                          |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `accepted`       | The authority recorded acceptance durably and has yet to enter the dispatch window in which effects could occur                                  |
| `inProgress`     | Dispatch is in progress or a verifiable result is pending                                                                                        |
| `succeeded`      | The method's success conditions were met. The operation and referenced turn have independent lifecycles                                          |
| `failed`         | There is evidence of failure. Further operations still follow the method, authorization, and concurrency rules                                   |
| `outcomeUnknown` | An effect may have occurred, and a trustworthy result is unavailable. Stop automatic resends. Querying or verifying the result is still possible |

Normal transitions are `accepted → inProgress → succeeded | failed | outcomeUnknown`. An operation may terminate as `failed` after acceptance and before dispatch when there is evidence that no effect occurred. An operation already in a terminal state can return that state immediately with the write response. Only trustworthy verification may turn `outcomeUnknown` into a definitive result. A client cannot display the accepted `Turn.stop` operation as confirmation that the turn stopped.

For example, an authorized new stop request may initially return `accepted`.

```jsonl
{"kind":"request","requestId":"req-stop","method":"Turn.stop","operationId":"op-1","params":{"sessionId":"session-a","turnId":"turn-a"}}
{"kind":"response","requestId":"req-stop","result":{"operationId":"op-1","status":"accepted","queryUntil":"2026-12-22T18:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-a"}}}
```

### Operation.get

This method is read-only. `params` contains exactly `operationId`, and the envelope must omit `operationId`. Send the query to the service that accepted the operation. Look up the operation ID in that service for the verified caller principal, independent of the original device or subscription. Recheck the current query authorization before responding. If the operation exists and is readable, return the same operation object shape. Return `forbidden` after authorization is revoked. Return `not_found` when ownership cannot be confirmed, just as for a missing record. Return `operation_expired` when ownership is confirmed and the caller is still authorized but the detailed record has expired. A missing record is insufficient to authorize automatic retries. Resend only when the authority can establish within its deduplication guarantee that dispatch did not occur and permits reuse of the original ID.

```jsonl
{"kind":"request","requestId":"req-2","method":"Operation.get","params":{"operationId":"op-1"}}
{"kind":"response","requestId":"req-2","result":{"operationId":"op-1","status":"outcomeUnknown","queryUntil":"2026-12-22T18:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-a"}}}
```

In the invalid example below, the request puts the queried object's ID in the write envelope and omits the query target from the parameters. The authority rejects the request and preserves the original operation state.

```jsonl
{"kind":"request","requestId":"req-3","method":"Operation.get","operationId":"op-1","params":{}}
{"kind":"response","requestId":"req-3","error":{"code":"invalid_request"}}
```

### Acceptance boundary

1. Each attempt for the same operation has its own request ID and shares the same operation ID. The authority looks up the record by verified principal and an operation ID unique within the service. Store the authorized resource, method, target, expected turn, and validated intent. Changing the target conflicts with the recorded intent. Request field order and transport metadata do not participate in intent comparison.
2. Before dispatch, atomically check authorization, revision conditions, and session state, and record acceptance at the same commit boundary. The same operation ID and intent return the recorded state. The same ID with a different intent returns a conflict. The authority's domain rules still arbitrate different operations. Recheck authorization when reading historical receipts.
3. Record successful acceptance and the actual outcome separately. If receipt of the outcome is unconfirmed, query by the original operation ID. For execution independently confirmed complete, record only the outcome. Retry with the original ID only when dispatch definitively did not occur and execution remains safe. If the receipt is lost after dispatch and trustworthy evidence is unavailable, display an unknown outcome and prohibit automatic resends. The Runtime and Worker each enforce their own deduplication guarantees.
4. The common protocol must explicitly state a query deadline or coverage scope. Clients attempt queries or resends only within the guaranteed window. The server retains evidence sufficient to reject expired replays, or rejects identifiers outside the guarantee before dispatch. Deleting a receipt and then accepting an old ID as a new request violates the deduplication guarantee. Archival, restarts, and policy changes must honor this constraint.

## Bounded transport and local diagnostics

Use independent budgets for control operations and high-volume data. Bound connection count, body bytes, maximum frame size, decompressed bytes, in-flight bytes, queue size, and time. Before allocating memory for a body, the server checks frame lengths that can be determined and enforces read deadlines on slow connections. The scheduler can prioritize control responses before large data blocks reach system buffers while preserving fair access for normal data. If a slow observer exceeds its budget, explicitly require recovery or close that subscription. The task continues. Terminal and file streams must preserve required bytes.

Keep only minimal diagnostic metadata, typed errors, controlled sampling, and bounded logs locally. Ordinary diagnostics must omit hidden content, bodies, credentials, native error stacks, access links, and actual workspace paths. Export requires the user to inspect, redact, and approve it. The product does not automatically upload usage statistics, telemetry, crashes, or execution diagnostics, and provides no vendor accounts. Users configure external Agents, networks, and models. Record those flows separately from product traffic.

## Evolution and merge acceptance

Version negotiation selects a common version from the explicitly supported sets and returns a stable error on failure. New capabilities require declaration before use and still undergo separate authorization. Method and event IDs cannot be reused with different meanings. Changes to ignorable display fields must be additive. Enable new authorization restrictions via new capabilities or independently versioned requests. Older endpoints must reject such requests and must never fall back to behavior that broadens authorization. Unknown events that may change local domain state should trigger safe resynchronization or an explicit incompatibility signal. Advance cursors for ignorable events only as defined by the domain documentation.

Acceptance must verify identical results from two independent generation runs and no drift in committed snapshots, review of generation tool warnings, agreement between Rust and TypeScript on positive and negative examples in both directions, interoperability or explicit rejection between the previous release and the candidate, and consistent error and authorization semantics across transports. Strict JSON fixtures must cover at least escaped duplicate keys, positional arrays, non-string enums, integer overflow, missing values and null, oversized and fragmented input, unknown authorization fields, and incorrect epochs. Fault scenarios also check actual execution counts and release of peer resources.
