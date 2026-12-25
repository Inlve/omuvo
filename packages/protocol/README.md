# @omuvo/protocol

简体中文 · [English](README.en.md)

此包导出由 [Rust 协议 crate](../../crates/protocol/README.md)生成的 v1 线协议 TypeScript 类型、常量和 [JSON Schema](schema/v1.json)，并提供严格的控制消息校验入口 `decodeControlMessage`。默认入口 `.` 与子路径 `./v1` 导出同一份 v1 契约。

解码器基于原始 UTF-8 字节检查消息长度、嵌套深度、重复键、孤立代理项和安全整数范围，随后执行 JSON Schema 与跨字段语义校验。修改 Rust 协议定义后运行 `pnpm protocol:generate`，再通过 `pnpm protocol:check` 核对产物是否一致。

运行 `pnpm --filter @omuvo/protocol test` 执行与 Rust 共用的正负样例校验，运行 `pnpm --filter @omuvo/protocol typecheck` 执行类型检查。协议语义见 [v1 契约设计](../contracts/v1/README.md)。
