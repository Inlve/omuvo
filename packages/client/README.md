# @omuvo/client

简体中文 · [English](README.en.md)

`readWorkbench()` 查询当前配置版本。`saveWorkbench({expectedRevision, state})` 在版本匹配时替换配置，省略 `state` 可清除已保存的配置。两个方法分别依赖对应的协商能力。保存结果不明时，重新读取并比较当前配置，再决定如何处理。SDK 只发送一次保存请求，直接向调用方返回错误。

`startImage({sessionId, expectedRevision, text, pngBase64})` 沿用 `startTurn()` 的回执与恢复规则。仅当连接和所选 Profile 均声明 `Turn.startImage` 时开放操作。SDK 遇到失败不会重发图片或降级为纯文本轮次。详见[图片契约](../contracts/v1/sessions.md#图片轮次)。

`continueAfterUnknown({sessionId, expectedRevision, previousTurnId, text})` 在明确确认后提交一条新消息。调用方须确认当前连接和 Profile 声明支持该方法，并绑定已确认的上轮 ID 和会话版本。SDK 沿用轮次回执机制，结果不明时仅查询原回执。

Web 界面和 Electron 渲染进程共用此 SDK 连接 Rust Runtime。SDK 通过浏览器的已认证会话 Cookie，在同源 /v1 建立 WebSocket，使用 @omuvo/protocol/v1 校验消息，并只启用协商成功的方法。参见[会话契约](../contracts/v1/sessions.md)与[本地传输契约](../contracts/v1/transport.md)。

创建 RuntimeClient，监听连接状态并调用 connect()。用会话 ID 和监听函数订阅，视图移除时释放监听，应用退出时调用 close()。最后一个监听释放后，SDK 会释放对应的服务端订阅。重新连接时，SDK 重新协商，并从各订阅最后成功应用的游标恢复。每个事件作为一次更新应用。序号、会话纪元或数据投影校验失败时会启动恢复。恢复期间可以继续展示已有快照，写入需要等连接和订阅都就绪。

快速切换会话时，SDK 将待响应的订阅和退订计入每连接最多八个订阅名额。视图撤销后，迟到的成功回执仍会按订阅 ID 退订，迟到的明确拒绝释放名额。SDK 最多额外等待一个请求超时窗口。结果仍不明确时，SDK 重连并恢复仍需订阅的视图。

SDK 通过握手请求 `Session.activity`。支持此能力的运行层在握手返回活动快照，随后推送变化。SDK 通过 `watchState` 发布活动摘要，断线时清除旧的活动数据，重连后采用新快照。旧运行层可继续提供会话订阅与会话详情。

协商到 `Session.history` 且所选 Profile 支持时，可调用 `history(sessionId, beforeItemId)`。SDK 检查返回的会话和锚点与请求一致，并独立于实时订阅交付历史页。调用方可在视图切换时丢弃旧结果，搜索范围限于已加载的内容。详见[历史契约](../contracts/v1/sessions.md#较早历史)。

SDK 在握手中请求 `Agent.profiles` 元数据。服务端支持时，就绪连接状态提供 `profiles` 列表，重连后以新握手为准。创建会话时可传 `profileId`，已有会话的后续操作始终使用会话 ID。

SDK 也会请求 `Agent.profileStatus`。支持此能力的运行层返回各 Profile 的可用状态、当前连接获准的能力和历史读取状态。握手和会话列表返回后，SDK 通过 `watchState` 发布变化。历史读取失败在分页过程中累积，重新读取首页成功后重算。旧版运行层继续使用原有元数据和连接级能力。Profile 状态用于展示可用操作，运行层仍在执行时授权每个请求。

创建会话、提交或停止轮次、答复交互经运行层接受后会返回操作回执。resource_exhausted 等明确拒绝会直接返回。遇到 unavailable、internal_error 等结果不确定的情况，SDK 用原操作 ID 查询回执，不自动重发写操作。查询无法确认结果时返回带原操作 ID 的 outcome_unknown。提交轮次的回执确认成功后，再清除草稿。订阅、历史投影和待处理请求均存放在内存中。

由用户主动触发 `inspect(profileId)`，读取所选 Profile 声明的权限策略和模型选项。SDK 校验回显的 Profile ID，连接已协商查询能力才提交显式模型或强度。运行层仍须核验 Profile 和当前轮次能否使用这些选项。

会话订阅默认请求 `Session.model` 投影；从已应用的快照或增量读取可选的原生会话配置和轮次报告模型。老运行层不提供此投影时无需改变调用方式。

运行 pnpm --filter @omuvo/client test 验证传输故障场景，运行 pnpm --filter @omuvo/client typecheck 检查浏览器 SDK 的 TypeScript 类型。
