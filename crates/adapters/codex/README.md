# omuvo-codex-adapter

简体中文 · [English](README.en.md)

此 crate 对应 Rust Runtime 到 Codex 原生进程的适配边界。未来负责能力探测、原生会话与工具投影，并遵循 [v1 会话契约](../../../packages/contracts/v1/sessions.md)。

当前提供 Codex 的展示标识，声明空方法集。Rust 入口不探测或启动 Codex，现有 Node 适配器继续承载真实会话。Rust Runtime 的自检命令见[开发指南](../../../docs/development.md)。
