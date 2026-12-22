# omuvo-protocol

简体中文 · [English](README.en.md)

此 crate 定义跨语言传输所需的 Rust 协议类型和公共规则。服务行为以 [v1 公共契约](../../packages/contracts/v1/core.md)为准。

当前范围覆盖草案 v1 的方法名称和能力集合选择。客户端请求和服务端实现的交集才可被选中，写操作要求同时选中 `Operation.get`。版本与方法名区分大小写。下一批补齐原始 JSON 校验、鉴权连接上下文、DTO 与 TypeScript、JSON Schema 生成。

单元测试覆盖不兼容版本、重复请求、未知方法、缺少回执查询与空实现。测试命令见[开发指南](../../docs/development.md)。
