# omuvo-codex-adapter

简体中文 · [English](README.en.md)

适配器声明默认的 `codex` [Agent Profile](../../agent-core/README.md)，将会话目录、原生 ID、时间戳、建会话与轮次调用的结果转换为类型化数据。若请求已发出但无法确认原生 ID，Runtime 会保留结果未知的状态。

此 crate 通过 stdio 上逐行传输的 JSON，将 Rust Runtime 接到原生 Codex app-server。[v1 会话契约](../../../packages/contracts/v1/sessions.md)中的会话权限、操作回执、事件投影和客户端订阅归 Runtime 管理。

适配器初始化并复用一个进程，用于列出和读取历史、创建和续接会话、释放会话、提交和中断轮次。读取历史时不会调用 `thread/resume`。创建和续接时请求只读沙箱及按需审批。Runtime 校验会话的工作目录并管理写入归属。

`thread/start` 和 `thread/resume` 都通过请求传入会话级设置 `thread_unload_delay_secs = 0`。Runtime 释放空闲租约后，Codex 可以立即卸载由 omuvo 管理的会话。Runtime 仍会等待原生卸载确认，再续接该会话。

事件接收器传递会话通知、命令和文件审批、用户输入请求以及原生交互确认。提交交互响应只确认消息已写入 stdin，原生处理结果通过独立的 `serverRequest/resolved` 确认。适配器会拒绝无法处理的原生请求，并限制帧大小、请求队列、事件缓冲和等待时间。请求发出后若传输中断，操作结果为未知。
