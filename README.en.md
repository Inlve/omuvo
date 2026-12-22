# omuvo

[简体中文](README.md) · English

omuvo is a local-first agent workbench. Its desktop and browser interfaces connect to Codex sessions on your machine.

## Current capabilities

- Browse and search loaded local sessions, open conversation history, or start a session.
- Send messages, stop execution, handle approvals, and answer requests.
- View messages, public reasoning summaries, plans, tool calls, and output. Markdown supports tables and code highlighting.
- Reconnect to a session and read its latest state when the browser connection drops.

The project is in early development. The local TypeScript Runtime drives real sessions. The Rust Runtime and Worker provide standalone diagnostic entry points. The current release workflow can produce static Web assets. Desktop installers are pending.

## Documentation

- [Contributing guide](CONTRIBUTING.en.md)
- [Development guide](docs/development.en.md)
- [Conversation API and draft v1 protocol](packages/contracts/v1/README.en.md)
- [Versioning and releases](docs/releases.en.md) and [changelog](CHANGELOG.en.md)
- [Security policy](SECURITY.en.md), [code of conduct](CODE_OF_CONDUCT.en.md), and [support](SUPPORT.en.md)
