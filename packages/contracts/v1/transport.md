# v1 本地传输

[English](transport.en.md) · 简体中文

Rust Runtime 在 127.0.0.1 上使用同一个 HTTP Origin 提供 Web 成品与 v1 协议。启动时选择可用端口。桌面壳和浏览器使用同一个协议入口。远程网络与设备配对另有契约。

## 启动与访问

启动 omuvo-runtime 前，确保 PATH 中有本机 Codex 可执行文件，且 apps/web/dist 中有已构建的 Web 成品。可使用 --codex、--workspace、--state-dir、--web-root 指定路径，也可分别设置环境变量 OMUVO_CODEX_EXECUTABLE、OMUVO_RUNTIME_WORKSPACE、OMUVO_RUNTIME_STATE_DIR、OMUVO_WEB_ROOT。工作区默认为启动目录。运行状态默认写入 ~/.omuvo/runtime-v1，要求使用 Git 工作区之外的私有目录。

直接启动时，stdout 输出一个一次性控制链接，请在五分钟内打开。GET /connect?token=… 会消耗该凭据，设置 HttpOnly、SameSite=Strict 会话 Cookie，并重定向至 /。独立会话需要使用不同的浏览器配置文件或 Cookie 存储。重启 Runtime 会签发新的启动凭据和 Cookie。退出 Runtime 会撤销它签发的访问权限。

可信父进程可用 --ready-json 启动 Runtime，并通过私有管道读取 stdout。该模式输出一行 JSON，以换行结束。

```json
{
  "kind": "omuvo.runtime.ready",
  "origin": "http://127.0.0.1:43210",
  "controlUrls": [
    "http://127.0.0.1:43210/connect?token=…",
    "http://127.0.0.1:43210/connect?token=…"
  ],
  "observeUrl": "http://127.0.0.1:43210/connect?token=…"
}
```

两个控制链接提供独立凭据，并归属同一个本地主体。观察链接提供只读会话和订阅，仍受能力协商及授权约束。访问链接和 Cookie 都是持有者凭据。调用方应通过私有管道接收原始输出，仅向用户显示需要使用的访问链接。

## 消息与恢复

使用同源 Cookie 建立 ws://127.0.0.1:<port>/v1 连接。升级请求必须提供与当前环回地址完全相符的 Host 和 Origin。传输使用 UTF-8 WebSocket 文本消息，每条完整消息携带一个 v1 JSON 信封。帧与拼接后的消息均受 65,536 字节上限约束。首条有效请求为 Protocol.hello。响应与订阅事件共用同一个连接。

遇到格式无效或不支持的消息、队列耗尽或写入阻塞时，Runtime 关闭连接。无法安全关联 ID 的无效帧没有响应信封。重连时复用浏览器会话，重新协商，然后用客户端最后成功应用的游标订阅。写请求可能已经抵达 Runtime 时，使用原操作 ID 调用 Operation.get 以恢复结果。断开连接不能证明写请求失败。参见[通用契约](core.md)和[会话契约](sessions.md)。

服务最多允许 16 个并发 WebSocket，每条连接最多缓存 16 个待处理请求。断开时清理队列中尚未启动的请求。正在处理的命令可能在断开后继续生成操作回执或 Agent 输出。Web 资源响应设置同源内容安全策略和禁止发送 Referer 的策略。常规诊断不记录消息正文或凭据。
