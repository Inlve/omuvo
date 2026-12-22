# omuvo

## Unreleased

- Add Runtime-host opt-in to Claude Code approvals for workspace file reads, with native outcome confirmation and tool status in the workbench.
- Discover local Pi alongside Codex and Claude Code, stream text through native RPC, and resume the same Pi conversation across clients and Runtime restarts.
- Discover local Claude Code alongside Codex, choose an Agent when starting a conversation and resume native text sessions using their original Profile.
- Reuse a Claude Code stream-json process for consecutive turns in one session and resume its native history after Runtime restart.
- Route Codex and Claude Code through a shared Runtime lifecycle that keeps native turn identity and write receipts aligned, rejects late events from previous turns, and preserves unknown outcomes after an unconfirmed dispatch.
- Document shared Agent lifecycle acceptance cases for adapter integration, event ordering, unknown outcomes, and authorization.

- Move the desktop app, Web app, session service, and shared packages into a TypeScript workspace with common check and build commands.
- Add buildable Rust entry points for protocol negotiation, the Runtime, and the Worker, along with version checks and the release workflow.
- Add Simplified Chinese and English project documentation and English-language contribution and security review guidance.
- Define the v1 wire contract in Rust, generate TypeScript and JSON Schema, and verify shared protocol fixtures and generated artifacts in CI.
- Add a local Rust Runtime and Codex adapter with authenticated WebSocket sessions, durable operation receipts and resumable subscriptions.
- Connect Electron and Web to the Rust Runtime through one client SDK and exercise both interfaces against a shared session.

## 0.1.0

- Establish the initial project baseline with local Codex sessions, the Electron and Web workbench, and draft v1 protocol documentation.
