# omuvo-runtime

简体中文 · [English](README.en.md)

Runtime 管理会话、Agent Profile、审批、订阅和 Harness 适配。协议边界参见 [v1 会话契约](../../packages/contracts/v1/sessions.md)。

连接协商汇总可用 [Agent Profile](../agent-core/README.md) 支持的动作，再与连接权限求交。支持发现 Profile 的客户端可在握手时获取可用列表。Runtime 按会话原有 Profile 路由读取和写入，独立校验权限、会话状态和续接能力。数据库按 Profile 和原生会话 ID 建立映射，旧版 Codex 会话的公开 ID 和回执保持稳定。

适配器以统一的类型报告会话、派发、轮次、交互和释放证据。Runtime 按 Profile、会话和当前轮次校验事件。收到可信的终止证据后可以直接结束轮次。适配器在派发前断连时，Runtime 将预留操作标记为失败。派发后断连时，Runtime 保留写入槽位，直到拿到可信的结果证据。释放通知可以触发资源检查，只有当前释放尝试的确认证据才能清除租约。

Rust Runtime 复用一个本机 Codex `app-server` 进程。Claude Code 首轮使用预留的会话 UUID，文本模式下同一会话的后续轮次复用开启的 `stream-json` 进程。释放进程或重启 Runtime 后，下次发送通过原生 `--resume` 接续已持久化的会话。打开历史会话只读取原生记录。发送草稿先校验写入版本和工作区，保留会话的写入槽位，再按需续接。空闲写入租约一分钟后或达到容量时释放，续接前等待原生释放确认。Runtime 为最多 16 个空会话保留容量。Claude 空会话在原生 CLI 写入记录之前仅在本次 Runtime 进程中存在。

每条已认证连接共用一个有界队列传输响应和会话事件。订阅在同一个提交点接收快照和序列位置。重连时，客户端可凭绑定到调用方、会话和回执查看权限的游标重放最近 64 次变更。权限变化、游标过期、Runtime 重启或投影被淘汰后，客户端收到新快照。关闭客户端时，观察资源与原生任务各自独立管理。

操作回执可查询 24 小时。过期后仍保留主体和操作 ID，防止重复执行。每个数据库最多保留 65,536 个操作 ID，包含过期记录。到达上限后，已有记录仍可按有效期查询，新操作返回 `resource_exhausted`。当前版本尚无安全轮换机制。请勿通过删除数据库重试结果不明的操作。

私有状态目录内保存 SQLite 操作回执、原生 ID 与公开 ID 的映射、工作区绑定和游标认证密钥。Runtime 在调用原生操作前写入接收与分派状态，重启后把未确认的已中断操作标记为 `outcomeUnknown` 并保留其操作 ID。对话正文由各自的 Agent 保存。已开始的任务若无法验证已结束，重启后仍会阻止新的写入。

默认尝试发现 PATH 中的 `codex`、`claude` 和 `pi`。可通过 `--codex PATH` 或 `OMUVO_CODEX_EXECUTABLE` 指定 Codex，通过 `--claude PATH` 或 `OMUVO_CLAUDE_EXECUTABLE` 指定 Claude Code，通过 `--pi PATH` 或 `OMUVO_PI_EXECUTABLE` 指定 Pi。显式配置可执行文件时，只加载已指定的适配器。未加载默认 Codex Profile 时，客户端须请求 Profile 发现才能新建会话。Claude 和 Pi 适配器提供工作区内的历史、流式文本和停止，当前文本模式关闭原生工具和审批。Pi 使用原生 RPC 与会话文件，并沿用本机的模型配置。启动和验证命令见[开发指南](../../docs/development.md)。

在 Unix 的 Runtime 主机上配合 Claude Code 2.1.352 使用时，将 `OMUVO_CLAUDE_CONTROLS` 指向内容为 `{"read":true}` 的可信本地 JSON 文件的绝对路径，可启用 Claude 的 `Read` 审批。通过 Runtime 环境设置 `ANTHROPIC_BASE_URL` 和模型供应商所需凭据。审批模式每轮使用独立进程，通过运行层环境路由模型，并关闭用户和项目设置加载。逐次审批仅适用于当前工作区内符合条件的普通文件。只读客户端可以查看请求，控制端才可以提交审批。获准读取的内容进入 Claude 的原生模型上下文，交互层仅接收审批和工具状态。技能和 MCP 仍处于关闭状态。
