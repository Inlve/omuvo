# omuvo-protocol

[简体中文](README.md) · English

`SESSION_MODEL_CAPABILITY` requests separate native settings and turn model reports on session subscriptions. Legacy clients receive neither field. Identifiers use the Agent option byte budget. See the [model contract](../../packages/contracts/v1/sessions.en.md#agent-reported-model).

`Workbench.read` and `Workbench.save` exchange bounded workbench preferences and explicitly saved drafts. Both decoders check the same layout ranges, record counts, identifiers and organization references. The Runtime owns authorization and conditional writes. See the [continuity contract](../../packages/contracts/v1/sessions.en.md#workbench-continuity).

`Agent.inspect` returns a bounded Profile capability and model catalog. The decoders reject duplicate or invalid options and effort overrides without a model. The Runtime authorizes catalog access and model selection. See the [native inspection contract](../../packages/contracts/v1/sessions.en.md#native-capability-inspection).

`Turn.startImage` is a negotiated write. Both decoders enforce the UTF-8 prompt budget and accept only canonical, bounded base64. The Runtime verifies the PNG header and size before dispatch. See the [image contract](../../packages/contracts/v1/sessions.en.md#image-turns).

This crate defines Rust protocol types and shared rules for cross-language transport. Service behavior follows the [v1 core contract](../../packages/contracts/v1/core.en.md).

The crate provides v1 wire types, capability selection, and strict decoding with `decode_message`. Pass the original UTF-8 bytes so the decoder can reject duplicate keys, enforce message and nesting limits, and check positional arrays before the message reaches dispatch. The Runtime owns authentication, authorization, request/response correlation, and session state transitions.

`AGENT_PROFILE_STATUS_CAPABILITY` requests the optional `ProfileStatus` inventory on hello and session listing. The byte decoders check Profile ID uniqueness, availability and capability consistency, and that the handshake cannot advertise extra methods for a Profile.

`SESSION_ACTIVITY_CAPABILITY` requests the optional hello snapshot and subsequent `Session.activity` events, independently of full session subscriptions. The byte decoders check hello method dependencies, distinct session IDs, paired turn ID and status, and whether attention is valid for that turn state. See the [activity contract](../../packages/contracts/v1/sessions.en.md#background-session-activity).

`Session.history` is a negotiated read for older items. Rust and TypeScript validate distinct item IDs, exclusion of the echoed anchor, and the page's item and byte limits. The Runtime validates session ownership and chronological order from the authorized native source. See the [history contract](../../packages/contracts/v1/sessions.en.md#older-history).

From the repository root, run `cargo run --locked -p omuvo-protocol --bin generate` to regenerate the TypeScript declarations and JSON Schema. Add `-- --check` to detect drift without writing files. The JSON Schema describes parsed values, while the byte decoders also enforce JSON representation and semantic rules such as calendar validity. See the [development guide](../../docs/development.md) for the shared fixture checks.
