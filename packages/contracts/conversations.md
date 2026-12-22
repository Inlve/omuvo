# 本机会话接口

[English](conversations.en.md) · 简体中文

- 运行层入口 `startRuntime({port = 0})` 返回 `{url, close}`。由启动器将一次性 `url` 交给客户端，连接成功后浏览器使用 HttpOnly、SameSite=Strict 的会话 Cookie。JSON 写请求还要来自当前页面来源。该 URL 是凭据。
- `GET /api/status` 返回 `{available, error?}`。启动失败时返回说明。
- `GET /api/sessions?cursor=&archived=false` 返回 `{sessions, nextCursor}`。会话为 `{id,title,cwd,agent,createdAt,updatedAt}`。
- `POST /api/sessions` 接受空对象，返回会话摘要。
- `GET /api/sessions/:id` 返回 `{session,items,running,turnId,error,requests,revision}`。该请求只读。
- `GET /api/sessions/:id/events` 是 SSE 流。每条默认 `message` 事件的 JSON 数据是相同结构的状态快照，建立连接时先发送当前状态。断线重连不重复启动轮次。
- `POST /api/sessions/:id/send` 接受 `{text}`，返回 `{turnId}`。首次向已有会话发送时，先原生续接，再启动轮次。
- `POST /api/sessions/:id/stop` 接受空对象，返回 `{ok:true}`。
- `POST /api/sessions/:id/respond` 接受 `{requestId,decision}` 或 `{requestId,answers}`，返回 `{ok:true}`。
- 单项事件为 `{id,kind,text,title?,status?}`，其中 kind 为 user、assistant、reasoning、plan 或 tool。推理内容仅保留公开摘要。
- 活动请求为 `{id,kind,title,reason,questions?}`。审批 kind 为 approval，decision 为 accept、decline 或 cancel。提问 kind 为 input，answers 为问题 ID 到字符串数组的映射。
- API 错误返回 `{error,code}`。

已有记录读取使用 `thread/read`，打开时不取得写锁。发送时序列化同会话操作，检查历史工作目录可用，调用原生续接并核对工作目录，再发起轮次。运行层对会话释放中重复发送返回 409。新会话默认在当前 HOME 下启动，内置 Codex 沙箱为只读，原生审批由用户逐项决策。命令和文件审批仅接受单次批准、拒绝或取消。其他原生交互按不支持处理。界面状态不会记录用户输入到产品日志，Codex 原生历史按原生行为持久化。仅支持进程存活时的实时重连，Runtime 退出后的历史由 Codex 原生持久化提供。

使用 `pnpm --filter @omuvo/runtime test` 运行集成验收。测试使用临时 HOME 和 CODEX_HOME、真实 Codex app-server 和回环 Responses 夹具。无需真实模型帐户或历史。
