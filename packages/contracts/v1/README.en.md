# omuvo v1 contract design

English · [简体中文](README.md)

The standalone [Rust protocol crate](../../../crates/protocol/README.en.md) defines the v1 wire contract for strict JSON control messages and generates [TypeScript types](../../protocol/src/v1.generated.ts) and [JSON Schema](../../protocol/schema/v1.json). Run `pnpm protocol:generate` after changing the wire contract. `pnpm protocol:check` compares both generated files to the Rust output without writing them. Both language test suites consume shared positive and negative fixtures.

The behavior described here is the target for the Rust Runtime. The first production milestone uses local Codex as its reference, covering one session, one Agent Profile, and observation and control of the same session across clients. Local and remote connections share the same call and event semantics.

- The [common contract](core.en.md) defines authority across layers, request and event envelopes, versioning, identity, idempotency, and resource boundaries.
- The [session contract](sessions.en.md) defines session identity, turns, interactions, snapshots and deltas, and state recovery between the Runtime and native Agent.
- The [local transport contract](transport.en.md) defines loopback access, launcher output, WebSocket framing, and reconnect behavior.
- The [execution and authorization boundaries](execution.en.md) define which decisions belong to the Runtime, Worker, and native adapters, along with execution paths and recovery responsibilities.
- The [acceptance matrix](acceptance.en.md) defines observable results when two clients race to write or approve, disconnect, or move between turns in the same session. It also defines fault injection and pass criteria.

Desktop and Web share the [client SDK](../../client/README.en.md) to access the [Rust Runtime](../../../crates/runtime/README.en.md) over the [loopback transport](transport.en.md). Cross-device use requires separate identity, network, and recovery checks.
