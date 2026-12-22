# omuvo

简体中文 · [English](README.en.md)

omuvo 是本地优先的 Agent 工作台。桌面和浏览器共用一套界面，集中管理本机 Codex、Claude Code 和 Pi 会话。

## 当前能力

- 新建对话时选择可用的 Agent。打开历史对话时继续使用原来的 Agent。搜索范围为已加载的会话。
- [Claude Code](crates/adapters/claude/README.md) 支持当前运行目录及子目录内的原生对话历史、流式文本、停止与续接。默认使用文本模式。Runtime 主机可单独启用工作区文件读取审批。
- [Codex](crates/adapters/codex/README.md) 支持对话、停止、审批、回答请求以及查看公开推理摘要、计划和工具输出。
- [Pi](crates/adapters/pi/README.md) 使用本机 Pi 的模型配置，支持当前工作区内的原生会话历史、流式文本、停止与续接。此版本关闭 Pi 的工具、技能、MCP 和扩展。
- 两端的 Markdown 均支持表格与代码高亮。
- 浏览器连接中断后可重新订阅会话并读取最新状态。

桌面和 Web 共用[客户端 SDK](packages/client/README.md)，通过本机 WebSocket 连接 [Rust Runtime](crates/runtime/README.md)。可以在两个客户端查看同一任务。并发发送遇到冲突时，未发送的草稿留在当前窗口。Worker 仍为自检入口。当前发布流程可产出 Web 静态资源，桌面安装包尚未提供。

## 文档

- [贡献指南](CONTRIBUTING.md)
- [开发指南](docs/development.md)
- [对话接口和 v1 协议草案](packages/contracts/v1/README.md)
- [版本与发布](docs/releases.md)和[变更记录](CHANGELOG.md)
- [安全政策](SECURITY.md)、[行为准则](CODE_OF_CONDUCT.md)和[获取帮助](SUPPORT.md)
