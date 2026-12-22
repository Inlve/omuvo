# v1 契约验收

[English](acceptance.en.md) · 简体中文

以下为目标场景，以[会话契约](sessions.md)为行为依据。每项记录测试层、依赖版本、观察到的状态迁移及副作用计数。设计评审、适配器夹具和真实 Codex 集成的结果分别记录。

## 本机验证入口

- `pnpm test:desktop-web` 在同一台机器上启动 Electron、Chrome 控制端和独立的只读浏览器上下文。真实 Codex 路径连接本机模拟模型，验证单次发送、活动轮次刷新、断线期间追加 72 段输出、游标过期后恢复快照和 Markdown 渲染。预期模型只收到一次请求。
- 同一命令中的[脚本化适配器场景](../../../scripts/acceptance/desktop-web.test.ts)控制消息先后顺序，覆盖竞争发送、草稿隔离、相反审批决定、审批关闭事件回放和旧轮次停止。以原生调用记录核对审批只分派一次，每轮只中断一次。
- `OMUVO_TEST_IDLE=1 pnpm test:runtime` 使用临时 Codex 目录，验证空闲 65 秒后第二轮执行、重启后原生历史与标识一致，以及旧游标触发新快照。`pnpm --filter @omuvo/client test` 验证传输故障下的回执查询和订阅恢复。

这些入口覆盖下表的本机主流程和部分故障注入。尚需单独验证跨设备撤权、原生工具获批后的实际执行、全部崩溃时机以及不同版本的兼容性。

## 首条贯穿场景

使用隔离的现有会话 A 和另一会话 B，分别建立有控制权的客户端甲、乙和只读客户端丙。原生历史与配置使用临时目录。测试通过屏障控制派发、接收和断连时点，以可观察事件推进场景。

| 阶段             | 刺激                                                                                                                                                                                                            | 必须观察到的结果                                                                                                                                                                                                                                                                                                                   |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| V1-01 接入历史   | 甲和乙以 `Session.list` 找到 A，分别 `Session.subscribe`，甲切到 B 再返回 A                                                                                                                                     | 两端看到正确历史和会话身份。订阅与切换发起的原生写租约、续接、启动均为零。前一订阅迟到事件无法修改当前视图                                                                                                                                                                                                                         |
| V1-02 竞争发送   | 甲、乙向空闲 A 并发提交不同 `operationId` 的 `Turn.start`。丙也尝试启动                                                                                                                                         | 只受理一个有效请求，观察到一个新 `turnId` 和一次原生轮次启动。另一控制端收到明确冲突并保留草稿。丙被拒绝且未触发副作用                                                                                                                                                                                                             |
| V1-03 审批争用   | 等待该轮交互发布。丙尝试批准。甲、乙调用 `Interaction.respond`，提交相反的合法决定，同时另送过期或错绑的决定                                                                                                    | 只读、过期和错绑输入均被拒绝。恰有一个合法决定被消费并向原生端派发一次。持相同操作标识与意图重试得到同一结果，改意图得到冲突。批准和拒绝两个获胜分支分别跑，拒绝分支确认动作从未执行                                                                                                                                               |
| V1-04 短断线     | 在 A 继续输出时关闭甲的连接及乙的旧订阅。乙持自己的游标建立新连接并调用 `Session.subscribe`，注入重复和延迟的 `Session.changed`                                                                                 | 新订阅恢复同一轮次、历史及交互状态，从已提交的位置无缺口续接，重复帧不重复呈现。甲、乙的旧订阅均释放，无新增轮次或审批派发                                                                                                                                                                                                         |
| V1-05 超窗与换代 | 乙与甲同主体、同权限，断线期间错过 `interaction_closed`。重放保留期结束后，乙持过期游标重连。分别测试乙没有和已持有原 `operationId`，查询仍在回执有效期内。再制造运行代次变化，把旧订阅高序号帧延迟到新快照之后 | 明确回退至权威快照及后续增量。快照可显示该交互已不在待处理集合，不补发关闭事件的 `operationId`。没有原标识时，乙只显示当前状态和结果无法确认，不推断审批决定或操作结果，不重发审批。已有原标识且仍有查询权限时可调用 `Operation.get`。序号从新代次起点恢复，旧帧无法覆盖。增量缺口无法补齐时进入重同步，旧快照不能把缺口标成已恢复 |
| V1-06 迟到停止   | 第一次轮次结束后开始下一轮。提交目标 A 但绑定上一轮的 `Turn.stop`。切换至 B 后再让该请求抵达                                                                                                                    | 旧停止被拒绝，A 的当前轮与 B 均不受影响，原生中断派发为零。对 A 当前轮的合法停止只派发一次。界面区分已受理与原生端已确认停止                                                                                                                                                                                                       |

## 故障与边界

| 验收项       | 故障或负例                                                                                                                                                             | 通过条件                                                                                                                                                                                                                                                                                                                     |
| ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 操作回执     | 在派发前、派发后提交回执前、回执提交后送达前分别断开；在持久化层注入进程重启                                                                                           | 重查或重试保留原操作标识。已确认操作返回已有结果，首次派发前经证明可安全受理。对可能已发生且无法独立核验的副作用显示结果未知并停止自动重发。同时检查实际派发次数和持久结果，避免唯一键掩盖重复派发                                                                                                                           |
| 原生归属     | 历史会话由外部客户端占用、原目录缺失或换绑；恢复时原生不支持必需能力                                                                                                   | 返回可区分的原因，原先草稿仍在。调用计数证明未退回默认目录启动新轮，也未静默改变有效权限或换用别的 Agent                                                                                                                                                                                                                     |
| 授权变化     | 从等权设备接续，并在已订阅客户端上撤权；随后读、写、审批与按游标重连                                                                                                   | 换端保持仍有效的运行授权。撤权后停止该端读取和订阅，拒绝新增操作与审批。记录任务和订阅各自的结果。测试同权限不同设备、只读及未知身份                                                                                                                                                                                         |
| 审批关闭投影 | 分别使用与操作发起者同主体、但无操作查询权限的只读设备，以及有自身操作查询权限的另一已验证主体。两者均获准查看目标会话及交互关闭状态，分别接收实时事件和保留期内的重放 | 两种身份各在实时和重放路径收到 `interaction_closed` 及获准查看的关闭状态，四次投影都省略审批操作的 `operationId`、审批决定和提问答案                                                                                                                                                                                         |
| 严格 JSON    | 向原始入口投递重名键和转义后重名、未知权限字段、位置数组、对象形式的枚举、非法 UTF-8、过深和超长输入                                                                   | 在默认解析合并或标准化之前拒绝歧义。边界返回稳定错误，后端派发为零，下一条合法请求仍正常。成对比对生成 Schema、TS 消费行为与 Rust 入口的接受范围                                                                                                                                                                             |
| 流量与清理   | 阻滞一个订阅者，同时让另一个处理流式文字和控制操作；重复开关、切换和断线                                                                                               | 验证配置的单订阅与全局缓冲、重放及持久化上限，回收断开连接和计时器。慢端触发重同步或明确断开，快端结果完整。测停止、审批和撤权的反馈尾延迟，并按链路的验收预算判断                                                                                                                                                           |
| 隐私与内容   | 在提示、工具输出、路径、审批原因或身份材料中植入不同的测试标记，覆盖正常、拒绝、崩溃、重试与启动空闲                                                                   | 本地默认诊断和可展示错误均无测试标记。产品及依赖不上传使用数据、诊断或会话内容。用户明确配置并主动使用的 Agent 服务按其用途仅收必要数据，逐项记录授权、目的地和允许字段，单独核对越界。用户主动预览、脱敏并批准后的诊断导出单独验收。只展示公开推理摘要，未知类型安全降级。渲染夹具不因 Markdown、代码或附件引用触发外部请求 |
| 版本与生成   | 独立生成两次，再把当前版本和上一受支持的发行产物两两组合，加入未知展示字段和权限扩张负例                                                                               | 生成物一致，Rust/TS 对同一正负夹具达成一致。保留行为测试。未知授权或高版本必需能力默认拒绝，禁止用只理解宽松旧语义的路径回退                                                                                                                                                                                                 |

## 执行层次

1. 双语言契约测试覆盖序列化、生成漂移、兼容与错误分类。确定性状态机夹具覆盖所有故障注入点。
2. 运行层集成用真实进程和测试身份跑上表，保留原生端、持久化和副作用计数。首个本机贯穿验收再用临时历史、显式配置的本机 Codex、回环模型夹具和两个独立 GUI 会话核对用户体验。真实 Codex 不易触发的行为保留独立夹具结果，清楚标明覆盖层。
3. 跨机功能开放前，以相同语义复跑不同设备凭据、网络中断、撤权、慢端及部署所用的本机与远程传输。记录队列峰值、实际派发次数、错误和最终状态，以及 omuvo、运行层和执行层的内存、磁盘写入和出站行为。生产资源预算随目标硬件与链路设定。实验参数仅用于复现实验。

## 合成消息序列

甲和乙用同一主体的不同已授权设备连接 Runtime，已完成协议握手并启用下列方法。初始会话 `session-a` 处于空闲，写入版本为 `rev-1`。乙的订阅 `sub-b1` 已应用代次 `epoch-a` 的序号 `31`。测试时钟保持在所有回执的查询期限内。样例仅展示乙的流事件。

前两条启动请求并发到达，测试屏障让甲先受理。两个审批请求也并发到达，测试屏障让甲的决定先受理。代理在 Runtime 确认原生端消费后丢弃甲的 `req-a-choose` 响应，并关闭甲的连接。乙收到竞争失败后释放 `sub-b1`，用已协商的新连接从最后实际应用的 `cursor-32` 接续。乙有权查询同一主体在甲设备提交的操作，从序号 33 的交互关闭事件读取 `operationId` 后发出 `req-b-query`。

```jsonl
{"kind":"request","requestId":"req-a-start","method":"Turn.start","operationId":"op-a-start","params":{"sessionId":"session-a","expectedRevision":"rev-1","text":"运行合成任务"}}
{"kind":"request","requestId":"req-b-start","method":"Turn.start","operationId":"op-b-start","params":{"sessionId":"session-a","expectedRevision":"rev-1","text":"乙的草稿"}}
{"kind":"response","requestId":"req-a-start","result":{"operationId":"op-a-start","status":"accepted","queryUntil":"2030-01-01T01:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-1"}}}
{"kind":"response","requestId":"req-b-start","error":{"code":"conflict","details":{"reason":"stale_revision"}}}
{"kind":"event","event":"Session.changed","subscriptionId":"sub-b1","epoch":"epoch-a","seq":"32","cursor":"cursor-32","data":{"sessionId":"session-a","changes":[{"kind":"turn_set","turn":{"turnId":"turn-1","status":"running"},"revision":"rev-2"},{"kind":"interaction_opened","interaction":{"interactionId":"approval-1","turnId":"turn-1","kind":"approval","title":"批准合成动作","allowedDecisions":["acceptOnce","decline"]}}]}}
{"kind":"request","requestId":"req-a-choose","method":"Interaction.respond","operationId":"op-a-choose","params":{"sessionId":"session-a","turnId":"turn-1","interactionId":"approval-1","response":{"kind":"approval","decision":"acceptOnce"}}}
{"kind":"request","requestId":"req-b-choose","method":"Interaction.respond","operationId":"op-b-choose","params":{"sessionId":"session-a","turnId":"turn-1","interactionId":"approval-1","response":{"kind":"approval","decision":"decline"}}}
{"kind":"response","requestId":"req-a-choose","result":{"operationId":"op-a-choose","status":"succeeded","queryUntil":"2030-01-01T01:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-1","interactionId":"approval-1"}}}
{"kind":"response","requestId":"req-b-choose","error":{"code":"conflict","details":{"reason":"interaction_closed"}}}
{"kind":"request","requestId":"req-b-resume","method":"Session.subscribe","params":{"sessionId":"session-a","cursor":"cursor-32"}}
{"kind":"response","requestId":"req-b-resume","result":{"subscriptionId":"sub-b2","epoch":"epoch-a","seq":"32","cursor":"cursor-32","view":{"kind":"resume"}}}
{"kind":"event","event":"Session.changed","subscriptionId":"sub-b2","epoch":"epoch-a","seq":"33","cursor":"cursor-33","data":{"sessionId":"session-a","changes":[{"kind":"interaction_closed","interactionId":"approval-1","outcome":"responded","operationId":"op-a-choose"}]}}
{"kind":"request","requestId":"req-b-query","method":"Operation.get","params":{"operationId":"op-a-choose"}}
{"kind":"response","requestId":"req-b-query","result":{"operationId":"op-a-choose","status":"succeeded","queryUntil":"2030-01-01T01:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-1","interactionId":"approval-1"}}}
{"kind":"event","event":"Session.changed","subscriptionId":"sub-b2","epoch":"epoch-a","seq":"34","cursor":"cursor-34","data":{"sessionId":"session-a","changes":[{"kind":"turn_set","turn":{"turnId":"turn-1","status":"completed"},"revision":"rev-3"}]}}
{"kind":"request","requestId":"req-b-next","method":"Turn.start","operationId":"op-b-next","params":{"sessionId":"session-a","expectedRevision":"rev-3","text":"启动第二轮合成任务"}}
{"kind":"response","requestId":"req-b-next","result":{"operationId":"op-b-next","status":"accepted","queryUntil":"2030-01-01T01:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-2"}}}
{"kind":"event","event":"Session.changed","subscriptionId":"sub-b2","epoch":"epoch-a","seq":"35","cursor":"cursor-35","data":{"sessionId":"session-a","changes":[{"kind":"turn_set","turn":{"turnId":"turn-2","status":"starting"},"revision":"rev-4"}]}}
{"kind":"request","requestId":"req-b-old-stop","method":"Turn.stop","operationId":"op-b-old-stop","params":{"sessionId":"session-a","turnId":"turn-1"}}
{"kind":"response","requestId":"req-b-old-stop","error":{"code":"conflict","details":{"reason":"stale_turn"}}}
```

`req-a-choose` 的成功响应是故障注入前的服务端观测，甲没有收到，乙只能通过查询得知结果。测试另断言第一次竞争只派发一次原生启动，审批只派发一次，查询和订阅均未追加派发，过期停止的原生派发数为零。此序列展示一种合法交错。命令响应与流事件可异序抵达，自动化验收应按标识、顺序约束和执行计数判断。
