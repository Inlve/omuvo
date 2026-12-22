# omuvo-agent-core

简体中文 · [English](README.en.md)

这个 crate 定义 Agent Profile、动作和类型化原生结果。Profile 提供稳定的 ID、Agent 类型、显示名称及适配器支持的动作。原生会话和轮次标识由该 Profile 所属的 Harness 分配，Runtime 保留独立的公开标识。

Runtime 将适配器声明与连接权限求交，并在受理操作时检查会话归属和状态。创建和续接是独立动作，已加载的会话可以发送新一轮。断线、权限变更以及版本差异仍需按各自的信号处理。适配器声明目前由代码提供。

当前运行层可同时发现 Codex 和 Claude Code Profile。运行层按 Profile 路由，Codex 的原生交互和 Claude 的文本流分别投影到共享的会话协议。
