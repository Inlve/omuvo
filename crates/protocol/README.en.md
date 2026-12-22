# omuvo-protocol

[简体中文](README.md) · English

This crate defines Rust protocol types and shared rules for cross-language transport. Service behavior follows the [v1 core contract](../../packages/contracts/v1/core.en.md).

It currently covers draft v1 method names and capability selection. The negotiated methods are limited to the intersection of those requested by the client and those implemented by the server. Write methods require `Operation.get` to be selected too. Versions and method names are case-sensitive. Planned work includes raw JSON validation, authenticated connection context, DTOs, and generation for TypeScript and JSON Schema.

Unit tests cover incompatible versions, duplicate requests, unknown methods, missing operation status queries, and empty implementations. See the [development guide](../../docs/development.en.md) for the test command.
