# @omuvo/protocol

English · [简体中文](README.md)

This package exports the v1 wire protocol TypeScript types, constants, and [JSON Schema](schema/v1.json) generated from the [Rust protocol crate](../../crates/protocol/README.en.md), along with the strict `decodeControlMessage` validator. Both the default entry `.` and the `./v1` subpath export the same v1 contract.

The decoder validates raw UTF-8 bytes for message size, nesting depth, duplicate keys, lone surrogates, and safe integer bounds before running JSON Schema and cross-field semantic checks. After editing the Rust wire definitions, run `pnpm protocol:generate` and confirm consistency with `pnpm protocol:check`.

Run `pnpm --filter @omuvo/protocol test` to verify the shared positive and negative fixtures against the TypeScript decoder, and `pnpm --filter @omuvo/protocol typecheck` for type checking. See the [v1 contract design](../contracts/v1/README.en.md) for wire semantics.
