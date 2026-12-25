# omuvo v1 契约设计

[English](README.en.md) · 简体中文

独立的 [Rust 协议 crate](../../../crates/protocol/README.md) 定义严格 JSON 控制消息的 v1 线协议，并生成 [TypeScript 类型](../../protocol/src/v1.generated.ts)和 [JSON Schema](../../protocol/schema/v1.json)。修改协议后运行 `pnpm protocol:generate`。`pnpm protocol:check` 核对两份生成文件是否与 Rust 输出一致，检查过程中不会写入文件。Rust 和 TypeScript 两端使用共享的正负测试样例。

本文档的行为描述为 Rust Runtime 的实现目标。第一条正式交付以本机 Codex 为样板，覆盖一个会话、一个 Agent Profile，以及跨客户端观察和控制同一会话。同机及跨机交互共享调用与事件语义。

- [公共契约](core.md)定义层间权威、请求和事件信封、版本、身份、幂等和资源边界。
- [会话契约](sessions.md)定义会话身份、轮次、交互、快照增量，以及运行层与原生 Agent 之间的状态恢复。
- [本地传输契约](transport.md)定义环回访问、启动器输出、WebSocket 分帧与重连行为。
- [执行与授权边界](execution.md)定义 Runtime、Worker 和原生适配器的裁决职责、执行路径及恢复责任。
- [验收矩阵](acceptance.md)定义同一会话在双端争写、审批、断线和换轮次时的可观察结果，以及故障注入和通过条件。

桌面和 Web 共用[客户端 SDK](../../client/README.md)，通过[回环传输](transport.md)访问本机 [Rust Runtime](../../../crates/runtime/README.md)。跨设备能力需通过独立的身份、网络和恢复验收后开放。
