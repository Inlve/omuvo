# omuvo

[简体中文](README.md) · English

omuvo is a local-first agent workbench. Its desktop and browser interfaces bring local Codex, Claude Code, and Pi sessions together.

## Current capabilities

- Choose an available Agent for a new conversation. Existing conversations keep their original Agent. Search covers loaded sessions.
- [Claude Code](crates/adapters/claude/README.en.md) supports native conversation history within the Runtime workspace and its subdirectories, streaming text, stopping and resuming. Text mode is the default. The Runtime host can opt in to workspace file-read approvals.
- [Codex](crates/adapters/codex/README.en.md) supports chat, stop, approval and input requests, public reasoning summaries, plans and tool output.
- [Pi](crates/adapters/pi/README.en.md) uses the local Pi model configuration and supports native session history within the Runtime workspace, streaming text, stopping and resuming. This version disables Pi tools, skills, MCP, and extensions.
- Markdown supports tables and code highlighting in both clients.
- Reconnect to a session and read its latest state when the browser connection drops.

Desktop and Web use the same [client SDK](packages/client/README.en.md) to connect to the [Rust Runtime](crates/runtime/README.en.md) over a local WebSocket. Both clients can follow the same task. A conflicting send preserves the unsent draft in the current window. The Worker remains a diagnostic entry point. The release workflow can produce static Web assets. Desktop installers are pending.

## Documentation

- [Contributing guide](CONTRIBUTING.md)
- [Development guide](docs/development.md)
- [Conversation API and draft v1 protocol](packages/contracts/v1/README.en.md)
- [Versioning and releases](docs/releases.md) and [changelog](CHANGELOG.md)
- [Security policy](SECURITY.md), [code of conduct](CODE_OF_CONDUCT.md), and [support](SUPPORT.md)
