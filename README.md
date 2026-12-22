# omuvo

简体中文 · [English](README.en.md)

omuvo 是本地优先的 Agent 工作台。桌面和浏览器共用一套界面，连接本机 Codex 会话。

## 当前能力

- 浏览和搜索已加载的本机会话，打开历史会话或创建新会话。
- 发送消息、停止执行、处理审批和回答请求。
- 查看消息、公开推理摘要、计划、工具调用和输出。Markdown 支持表格与代码高亮。
- 浏览器连接中断后可重新订阅会话并读取最新状态。

当前版本处于早期开发阶段。真实会话由本机 TypeScript Runtime 驱动，Rust Runtime 和 Worker 提供独立的自检入口。当前发布流程可产出 Web 静态资源，桌面安装包尚未提供。

## 文档

- [贡献指南](CONTRIBUTING.md)
- [开发指南](docs/development.md)
- [对话接口和 v1 协议草案](packages/contracts/v1/README.md)
- [版本与发布](docs/releases.md)和[变更记录](CHANGELOG.md)
- [安全政策](SECURITY.md)、[行为准则](CODE_OF_CONDUCT.md)和[获取帮助](SUPPORT.md)
