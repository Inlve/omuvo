# omuvo-runtime

[简体中文](README.md) · English

The Runtime is responsible for sessions, agent profiles, approvals, subscriptions, and harness adaptation. Its protocol boundary is specified in the [v1 session contract](../../packages/contracts/v1/sessions.en.md).

The current binary reports diagnostic status, including the draft protocol version and an empty method set. It prints the status and exits without opening a network or IPC listener. Electron and Web still use the Node Runtime. See the [development guide](../../docs/development.en.md) for the startup and version commands.
