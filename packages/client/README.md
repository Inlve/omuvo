# @omuvo/client

简体中文 · [English](README.en.md)

Web 界面和 Electron 渲染进程共用此 SDK 连接 Rust Runtime。SDK 通过浏览器的已认证会话 Cookie，在同源 /v1 建立 WebSocket，使用 @omuvo/protocol/v1 校验消息，并只启用协商成功的方法。参见[会话契约](../contracts/v1/sessions.md)与[本地传输契约](../contracts/v1/transport.md)。

创建 RuntimeClient，监听连接状态并调用 connect()。用会话 ID 和监听函数订阅，视图移除时释放监听，应用退出时调用 close()。最后一个监听释放后，SDK 会释放对应的服务端订阅。重新连接时，SDK 重新协商，并从各订阅最后成功应用的游标恢复。每个事件作为一次更新应用。序号、会话纪元或数据投影校验失败时会启动恢复。恢复期间可以继续展示已有快照，写入需要等连接和订阅都就绪。

视图关闭时如果订阅请求仍在等待响应，SDK 会按迟到回执里的订阅 ID 退订。SDK 为该回执最多额外等待一个请求超时窗口。若仍无响应，SDK 会重连，释放该连接的订阅资源并恢复剩余视图。

SDK 在握手中请求 `Agent.profiles` 元数据。服务端支持时，就绪连接状态提供 `profiles` 列表，重连后以新握手为准。创建会话时可传 `profileId`，已有会话的后续操作始终使用会话 ID。

SDK 也会请求 `Agent.profileStatus`。支持此能力的运行层返回各 Profile 的可用状态、当前连接获准的能力和历史读取状态。握手和会话列表返回后，SDK 通过 `watchState` 发布变化。历史读取失败在分页过程中累积，重新读取首页成功后重算。旧版运行层继续使用原有元数据和连接级能力。Profile 状态用于展示可用操作，运行层仍在执行时授权每个请求。

创建会话、提交或停止轮次、答复交互经运行层接受后会返回操作回执。resource_exhausted 等明确拒绝会直接返回。遇到 unavailable、internal_error 等结果不确定的情况，SDK 用原操作 ID 查询回执，不自动重发写操作。查询无法确认结果时返回带原操作 ID 的 outcome_unknown。提交轮次的回执确认成功后，再清除草稿。订阅、历史投影和待处理请求均存放在内存中。

运行 pnpm --filter @omuvo/client test 验证传输故障场景，运行 pnpm --filter @omuvo/client typecheck 检查浏览器 SDK 的 TypeScript 类型。
