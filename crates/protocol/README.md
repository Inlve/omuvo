# omuvo-protocol

简体中文 · [English](README.en.md)

`SESSION_MODEL_CAPABILITY` 请求在会话订阅中区分原生配置和轮次报告模型。旧客户端不接收这些字段；模型标识沿用 Agent 选项的字节上限。见[模型契约](../../packages/contracts/v1/sessions.md#agent-报告的模型)。

`Workbench.read` 与 `Workbench.save` 传输有界的工作台配置和显式保存的草稿。两端解码器校验相同的布局范围、记录数量、标识符和组织关系。运行层负责授权和条件写入。详见[续接契约](../../packages/contracts/v1/sessions.md#工作台续接)。

`Agent.inspect` 返回有界的 Profile 能力和模型目录。解码器拒绝重复或无效的选项，以及没有指定模型的推理强度参数。目录访问与模型选择由运行层授权。详见[原生能力查询契约](../../packages/contracts/v1/sessions.md#原生能力查询)。

`Turn.startImage` 是协商后可用的写方法。两侧解码器检查正文的 UTF-8 字节上限以及规范、有界的 base64 编码。运行层在派发前核验 PNG 头和尺寸。详见[图片契约](../../packages/contracts/v1/sessions.md#图片轮次)。

此 crate 定义跨语言传输所需的 Rust 协议类型和公共规则。服务行为以 [v1 公共契约](../../packages/contracts/v1/core.md)为准。

此 crate 提供 v1 传输类型、能力协商和严格解码入口 `decode_message`。解码需传入原始 UTF-8 字节，以便在消息分派前拒绝重复键和位置数组，并检查消息大小和嵌套深度。认证、授权、请求响应关联和会话状态转换由运行层负责。

`AGENT_PROFILE_STATUS_CAPABILITY` 用于请求握手和会话列表中的可选 `ProfileStatus` 清单。字节解码器校验 Profile ID 唯一、可用状态与能力一致，并保证握手中的 Profile 能力都在已协商的方法范围内。

`SESSION_ACTIVITY_CAPABILITY` 用于请求握手中的可选活动快照和后续 `Session.activity` 事件，独立于完整会话订阅。字节解码器校验握手方法依赖、会话 ID 唯一、轮次 ID 与状态成对出现，并检查待处理交互类型是否适用于该轮次状态。详见[活动契约](../../packages/contracts/v1/sessions.md#后台会话活动)。

`Session.history` 是协商后可用的历史读取方法。Rust 和 TypeScript 校验项目 ID 唯一、排除回显的锚点，并检查页长和字节上限。运行层根据授权的原生历史校验会话归属与时间顺序。详见[历史契约](../../packages/contracts/v1/sessions.md#较早历史)。

在仓库根目录执行 `cargo run --locked -p omuvo-protocol --bin generate` 可重新生成 TypeScript 声明和 JSON Schema。追加 `-- --check` 可在不写入文件的情况下检测生成漂移。JSON Schema 描述解析后的值，字节解码器还会校验 JSON 表示和日期合法性等语义规则。共享样例的检查命令见[开发指南](../../docs/development.md)。
