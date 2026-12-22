# omuvo

[简体中文](README.md) · English

omuvo is a local-first agent workbench. Its desktop and browser interfaces connect to Codex sessions on your machine.

## Current capabilities

- Browse and search loaded local sessions, open conversation history, or start a session.
- Send messages, stop execution, handle approvals, and answer requests.
- View messages, public reasoning summaries, plans, tool calls, and output. Markdown supports tables and code highlighting.
- Reconnect to a session and read its latest state when the browser connection drops.

Desktop and Web use the same [client SDK](packages/client/README.en.md) to connect to the [Rust Runtime](crates/runtime/README.en.md) over a local WebSocket. Both clients can follow the same task. A conflicting send preserves the unsent draft in the current window. The Worker remains a diagnostic entry point. The release workflow can produce static Web assets. Desktop installers are pending.

## Documentation

- [Contributing guide](CONTRIBUTING.md)
- [Development guide](docs/development.md)
- [Conversation API and draft v1 protocol](packages/contracts/v1/README.en.md)
- [Versioning and releases](docs/releases.md) and [changelog](CHANGELOG.md)
- [Security policy](SECURITY.md), [code of conduct](CODE_OF_CONDUCT.md), and [support](SUPPORT.md)
