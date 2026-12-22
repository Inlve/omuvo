# omuvo-agent-core

[简体中文](README.md) · English

This crate defines Agent profiles, actions, and typed native results. A profile provides a stable ID, Agent kind, display name, and the adapter's supported actions. The profile's harness assigns native session and turn IDs. The Runtime maintains separate public IDs.

The Runtime intersects adapter declarations with connection permissions and checks ownership and session state when accepting actions. Creation and resumption are independent actions. A loaded session can start another turn. Connection loss, permission changes, and version differences each have their own signals. Adapters currently declare support in code.

The Runtime can discover Codex and Claude Code profiles together. It routes by profile, then projects native Codex interactions and Claude text streams onto the shared session protocol.
