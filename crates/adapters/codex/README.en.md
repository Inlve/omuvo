# omuvo-codex-adapter

[简体中文](README.md) · English

This crate defines the adapter boundary between the Rust Runtime and the native Codex process. It will handle capability detection and project native sessions and tools according to the [v1 session contract](../../../packages/contracts/v1/sessions.en.md).

The crate currently exposes the Codex identifier and declares an empty method set. The Rust Runtime does not probe or start Codex yet. The existing Node adapter continues to handle real sessions. See the [development guide](../../../docs/development.en.md) for the Runtime diagnostic command.
