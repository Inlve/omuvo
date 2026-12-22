# omuvo v1 contract design

English · [简体中文](README.md)

The standalone [Rust protocol crate](../../../crates/protocol/README.en.md) defines the v1 wire contract for strict JSON control messages and generates [TypeScript types](../../protocol/src/v1.generated.ts) and [JSON Schema](../../protocol/schema/v1.json). Run `pnpm protocol:generate` after changing the wire contract. `pnpm protocol:check` compares both generated files to the Rust output without writing them. Both language test suites consume shared positive and negative fixtures.

The behavior described here is the target for the Rust Runtime. The first production milestone uses local Codex as its reference, covering one session, one Agent Profile, and observation and control of the same session across clients. Local and remote connections share the same call and event semantics.

- The [common contract](core.en.md) defines authority across layers, request and event envelopes, versioning, identity, idempotency, and resource boundaries.
- The [session contract](sessions.en.md) defines session identity, turns, interactions, snapshots and deltas, and state recovery between the Runtime and native Agent.
- The [local transport contract](transport.en.md) defines loopback access, launcher output, WebSocket framing, and reconnect behavior.
- The [execution and authorization boundaries](execution.en.md) define which decisions belong to the Runtime, Worker, and native adapters, along with execution paths and recovery responsibilities.
- The [acceptance matrix](acceptance.en.md) defines observable results when two clients race to write or approve, disconnect, or move between turns in the same session. It also defines fault injection and pass criteria.

## Transition from the current interface

The running Node Runtime continues to follow the [local session interface](../conversations.en.md). Use the table below to check semantic parity during implementation. The v1 column lists logical methods. HTTP routes, IPC framing, and subscription delivery are specified in their respective transport contracts.

| Current endpoint                                        | v1 design                                                            | Migration considerations                                                                                                                                                            |
| ------------------------------------------------------- | -------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/status`                                       | Connection handshake and Runtime and Agent Profile capability checks | Distinguish Runtime reachability, protocol compatibility, and Agent availability. Fall back to minimal behavior when native capabilities are unknown                                |
| `GET /api/sessions`, `POST /api/sessions`               | `Session.list`, `Session.create`                                     | Preserve authorized access to native history. On creation, bind an Agent Profile and optional workspace, and deduplicate by operation ID                                            |
| `GET /api/sessions/:id`, `GET /api/sessions/:id/events` | `Session.subscribe`, `Session.changed`, `Session.unsubscribe`        | Join snapshots and events at the same commit point. Resume using the subscription, epoch, sequence number, and cursor. Neither preview nor unsubscribe requires a native write lock |
| `POST /api/sessions/:id/send`                           | `Turn.start`                                                         | Submit a write revision and operation ID. Acceptance and outcome can be checked independently. Start a turn only after the native session resumes successfully                      |
| `POST /api/sessions/:id/stop`                           | `Turn.stop`                                                          | Identify the expected turn explicitly and distinguish acceptance of the stop request from confirmation that execution stopped                                                       |
| `POST /api/sessions/:id/respond`                        | `Interaction.respond`                                                | Explicitly bind the session, turn, and interaction IDs. Consume each approval once and omit answers from closure broadcasts                                                         |

The local [Rust Runtime](../../../crates/runtime/README.en.md) exposes v1 session operations over the [loopback transport](transport.en.md). Desktop and Web will share a client SDK for session acceptance. Cross-device use requires separate identity, network, and recovery checks.
