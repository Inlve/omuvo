# omuvo

## Unreleased

- Split tests into cross-platform `test:unit` and native CLI `test:integration`, run `pnpm check:full` and `pnpm test:unit` in PR CI with pnpm/Cargo caches, and close TypeScript test and package boundary checking gaps.
- Retire the legacy TypeScript Node runtime (`apps/runtime`), `packages/host`, and superseded `conversations` docs; unify `@omuvo/protocol` on v1; add bilingual READMEs for `@omuvo/protocol` and `@omuvo/ui`; and extract shared loopback Responses SSE test helpers.
- Single-source `ERROR_REASON_CODES` and `RECEIPT_REQUIRED_CAPABILITIES` from Rust protocol definitions, modularize `wire`, `native`, and `writes`, expose `omuvo_runtime::server` behind the default `server` feature with direct HTTP/WS security tests, and probe colocated Web assets before falling back to debug paths.
- Separate desktop smoke verification into `scripts/acceptance/desktop-smoke.mjs`, support `OMUVO_RUNTIME_PROFILE=release`, modularize `apps/web/src/main.tsx` and `styles.css`, centralize Cargo and pnpm workspace dependency versions, and scope `.husky/pre-commit` checks to changed paths.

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
