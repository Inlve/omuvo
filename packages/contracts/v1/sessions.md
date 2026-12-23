# v1 会话行为契约

[English](sessions.en.md) · 简体中文

状态为设计评审。信封、错误分类和操作查验见 [公共契约](core.md)。现行接口见 [本机会话接口](../conversations.md)。

## 会话与权威来源

- 一个会话绑定一个 Agent Profile。Runtime 对会话命令受理、活动轮次、待处理交互和实时投影负责。原生 Harness 是已持久化历史的权威来源。工作区身份和文件版本由执行环境维持，Runtime 按已绑定的工作区使用。客户端仅保留视图和草稿。
- Runtime 维护本方会话与原生记录的稳定映射。同一个已授权 Runtime 上，通过列表、历史、实时订阅和重连获得同一个 `sessionId`。原生标识、配置目录和账号不能由客户端作为操作目标传入。会话列表由当前授权范围内的原生能力和 Runtime 已知的新建会话组成，分页游标只对当前筛选条件有效。
- 会话可无项目或 Git。新建采用绑定 Profile 的配置与可用工作区。已有会话在续接前核对工作区、Agent Profile 及原生会话归属。工作区缺失、重定向或权限无法核实时，返回明确原因。保留草稿和可读的历史。读取和预览无需申请原生写锁。
- 轮次、订阅和交互各有独立身份。关闭窗口、切换会话和退订只释放观察资源。允许 Runtime 回收空闲原生宿主租约，但活动轮次、待处理交互和执行中的副作用不受观察者数量影响。租约确认释放前不能再续接同一原生会话。

## 方法与状态转换

下表中的 `?` 表示缺失有效，显式 `null` 一律拒绝。以 `Id` 结尾的字段、`epoch`、`cursor` 和 `revision` 都是不透明的非空字符串。时间用与公共契约一致的 UTC 时间戳格式 `YYYY-MM-DDTHH:mm:ss.sssZ`。序号 `seq` 是规范十进制 uint64 字符串。页长 `limit` 为正且在运行端公布的上限之内的 JSON 安全整数，省略时由 Runtime 设置。未核实或不支持的原生能力由客户端禁用，同时由 Runtime 在受理时校验。

Runtime 声明的有效会话方法能力只说明该方法在当前连接上可用。具体 Agent Profile 的原生适配能力仍由 Runtime 核实。分页上限的发现方式留待设计。

| 方法                        | 参数和结果                                                                                               | 行为                                                                                                                                                                                    |
| --------------------------- | -------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Session.list`              | `{cursor?, archived?, limit?}` → `{sessions: SessionSummary[], nextCursor?, profileStatus?}`             | 只读分页。`archived` 为布尔值，默认 `false`。重复记录按 `sessionId` 归并。游标绑定筛选条件和当前可见范围，跨页原生历史更新可能改变结果                                                  |
| `Session.create`            | `{profileId?, workspaceId?}` → 操作回执，资源身份 `{sessionId}`                                          | 缺省 Profile 与工作区使用 Runtime 已配置的默认值。只有具备同一配置语义的候选可作为默认。受理时预留运行层会话 ID，原生新建确认并持久化映射后才在列表中显示                               |
| `Session.subscribe`         | `{sessionId, cursor?}` → `{subscriptionId, epoch, seq, cursor, view}`                                    | `view` 为 `{kind: "snapshot", snapshot: SessionSnapshot, resetReason?}` 或 `{kind: "resume"}`。先鉴权，再以原子边界连接当前投影与后续事件。重复订阅有独立观察资源，受连接与主体预算约束 |
| `Session.unsubscribe`       | `{subscriptionId}` → `{subscriptionId, closed: true}`                                                    | 退订绑定当前授权主体和连接。已释放和无法访问的订阅都不再可达，以相同结果确认且不影响其他订阅                                                                                            |
| `Session.history`           | `{sessionId, beforeItemId}` → `{sessionId, beforeItemId, timeline: Timeline}`                            | 可选的只读方法。返回紧邻锚点之前的可读历史页。                                                                                                                                          |
| `Turn.startImage`           | `{sessionId, expectedRevision, text, pngBase64}` → 与 `Turn.start` 相同的回执                            | 可选方法，发送一张 PNG 并启动轮次。                                                                                                                                                     |
| `Turn.start`                | `{sessionId, expectedRevision, text}` → 操作回执，资源身份 `{sessionId, turnId}`                         | `text` 非空白并受 UTF-8 字节预算约束。原子核对会话写入版本及活动轮次并预留唯一启动槽，再检查原生续接和工作区，最后提交原生启动                                                          |
| `Turn.continueAfterUnknown` | `{sessionId, previousTurnId, expectedRevision, text}` → 与 `Turn.start` 相同的回执                       | 可选方法，用户确认后在上一轮结果未明的会话中发送新文本。                                                                                                                                |
| `Turn.stop`                 | `{sessionId, turnId}` → 操作回执，资源身份 `{sessionId, turnId}`                                         | 只针对指定活动轮次。请求受理与执行已停止分别报告                                                                                                                                        |
| `Interaction.respond`       | `{sessionId, turnId, interactionId, response}` → 操作回执，资源身份 `{sessionId, turnId, interactionId}` | `response` 为 `{kind: "approval", decision}` 或 `{kind: "input", answers}`。仅首个有效决定消耗当前交互，派发结果未知时不自动重发                                                        |

对于请求过 `Agent.profileStatus` 的连接，成功的列表响应可包含最新的 [Profile 状态](core.md#protocolhello)。单个历史源失败时，页面可返回健康来源的会话，并为受影响的 Profile 设置 `historyUnavailable`。客户端据此区分结果不完整和历史为空，并可重新获取列表。

`Session.create`、`Turn.start`、`Turn.startImage`、`Turn.continueAfterUnknown`、`Turn.stop`、`Interaction.respond` 在请求信封携带 `operationId`。它们共用 [操作回执与 Operation.get](core.md) 的生命周期。表中的资源身份在受理时确定，并出现在每个回执的 `result.details`。重查时资源身份保持一致。退订和订阅的生命周期限定在连接中。

各写操作的 `succeeded` 有独立判据。

- `Session.create` 已确认原生新建，并持久绑定到所预留的 `sessionId`。
- `Turn.start` 已确认原生端实际启动该轮次，并建立原生轮次与 `turnId` 的对应。该轮次此后仍可正常失败、停止或完成。`Turn.startImage` 和 `Turn.continueAfterUnknown` 使用与 `Turn.start` 相同的成功判据。
- `Turn.stop` 已证实该轮次停止，或确定它在派发前就被撤销。若原生轮次抢先正常完成而停止未生效，操作为 `failed`，领域细分码为 `turn_already_completed`，轮次仍为 `completed`。
- `Interaction.respond` 已确认原生端消费本次决定或答案。只有本地写入成功却没有原生证据时，继续核对状态。断线导致最终无法判定时为 `outcomeUnknown`。批准引出的后续工具是否成功分别由轮次与执行结果报告。

`Session.subscribe` 首次请求直接返回快照。有效游标恢复时，回执中的 `seq` 和 `cursor` 标识客户端已应用的基点，服务端从下一条重放。已授权且可解析的游标若出现保留窗口过期、权威代次更换或视图变化，返回快照并在 `resetReason` 使用 `cursor_expired`、`epoch_changed` 或 `view_changed`。格式错误或资源归属不一致用 `invalid_cursor`，无需查询目标历史。

`expectedRevision` 取当前授权投影的会话写入版本 `revision`。它随轮次归属、绑定环境或有效会话策略等会影响启动命令的状态变化更新。纯输出追加和其他观察者连接无需改变它。过期版本请求须通过新投影重新确认。版本是作用域为该会话的不透明值，客户端只回传。

轮次状态 `status` 为 `starting`、`running`、`stopping`、`completed`、`stopped`、`failed` 或 `unknown`。等待用户响应通过待处理交互表达。Runtime 一次只为一个轮次持有启动槽。启动中也有 `turnId`。若此时收到有效停止，Runtime 阻止尚未派发的启动，或在拿到原生轮次后只请求停止该轮次。停止确认前仍要接收和核对原生事件，正常完成也可能先于停止生效。丢回执或进程退出时，只有确认派发边界后才能标记失败、已停止或结果未知。结果未知时保留原轮次和写入阻塞，直到查证原生状态或显式处置。外部应用持有原生写锁时返回会话占用，客户端保留草稿。

首版审批决定 `decision` 为 `acceptOnce`、`decline` 或 `cancel`，且必须出现在当前交互的 `allowedDecisions`。普通提问的 `answers` 为 `[{questionId, values: string[]}]`，每道题有且仅有一条答案。未定义的题目 ID、空值、重复选项和不符合题目模式的答案均拒绝。答复内容仅用于原意图，关闭交互事件不包含答案。敏感回答首版按不支持处理。Runtime 在受理时读取当前主体授权，核对交互归属、轮次、待处理状态及准确意图。原生请求结束、过期、轮次关闭或撤权后失效，同一请求不能审批两次。原生能力不支持的决定、未识别决定或新增未知权限字段一律拒绝。

### 上一轮结果未知后继续

客户端须协商 `Turn.continueAfterUnknown` 和 `Operation.get`，并在用户明确确认后提交新消息。参数为 `{sessionId, previousTurnId, expectedRevision, text}`。`previousTurnId` 和 `expectedRevision` 取自同一份当前授权投影。正文须含非空白字符，最多 8,192 个 UTF-8 字节。该操作沿用当前 Profile，仅支持文本输入。

Runtime 在同一受理边界检查会话写权限、预期版本和指定的未知轮次，防止并发写入，然后按普通启动步骤验证工作区与原生续接。回执绑定新 `turnId`，原轮次及其回执保留原本的未知结果。每次继续均需用户确认。收到冲突时保留草稿并刷新会话，发送结果不明时用本次 `operationId` 查询回执。

仅有缓存快照时不得继续。最新原生轮次须与原写入保留记录一致，包含用户消息且没有工具活动。Runtime 须确认受管进程已释放，并核对当前适配器代际。原生历史已变化或会话仍被占用时须重新核对。派发前准备失败时保留原写入记录。替换原写入记录和持久化新操作的派发状态须原子完成。

### 原生能力查询

`Agent.inspect` 是可选的只读方法。协商后发送 `{profileId}`，返回 `{profileId, policy, tools, mcp, skills, commands, models, modelStatus}`。查询描述当前集成为该 Profile 开放的能力，不启动轮次、建立回执或扩大授权。工具、MCP、Skills 字段反映本集成可用范围。`policy` 为 `read_only`、`ask_read` 或 `disabled`。`commands` 仅列出发现的命令标识，不定义执行路径。

模型选项为 `{model, label, efforts, image}`，最多 32 个不同模型 ID。每个模型最多有八个不同的推理强度 ID，并声明图片输入能力。命令列表最多有 32 个不同标识。上述标识和名称非空白，不含控制字符，每项最多占 128 个 UTF-8 字节。`modelStatus` 可为 `available`、`partial`、`unsupported` 或 `unavailable`。不支持或无法获取的目录返回空模型列表。目录部分可用时，只能选择实际返回的选项。

协商到 `Agent.inspect` 后，`Turn.start` 与 `Turn.startImage` 可带可选的 `model`、`effort` 字段。指定推理强度时必须同时提供模型。运行层根据当前授权的 Profile 校验模型和强度，图片轮次派发前另行核验模型图片输入能力。已变化或无法使用的选项会被拒绝。两个字段均省略时，沿用 Profile 原有行为。

### 图片轮次

`Turn.startImage` 沿用 `Turn.start` 的授权、工作区、预期版本、当前轮次和原生确认检查。连接须协商 `Turn.startImage` 和 `Operation.get`，选中的 Profile 也须支持图片输入。如果图片能力不可用，由用户决定是否另发文本。

非空白正文最多 8,192 个 UTF-8 字节。`pngBase64` 使用标准的带填充 base64，填充位须规范，且不含空白。解码后不超过 32 KiB，字段不接收 URL 或文件名。运行层在派发前核验 PNG 签名、IHDR 和非零尺寸，最大 2,048 × 2,048。完整控制帧仍受协商的消息尺寸限制。

运行层仅为指定轮次把图片发给配置的原生 Agent。时间线、操作回执和日志省略图片正文。发送前，客户端提示原生 Agent 可能保存图片，且其配置的模型提供方可能收到图片。

### 工作台续接

`Workbench.read` 接收 `{}` 并返回 `{revision, state?}`。`Workbench.save` 接收 `{expectedRevision, state?}`，仅在版本匹配时替换配置，返回同样的形状。省略 `state` 表示清除。成功的更新使用新版本，清除也会推进版本。版本不匹配时返回原因为 `stale_revision` 的 `conflict`。两个方法各自协商，均限定在当前 Runtime 工作区和主体的控制授权范围内。请求均省略 `operationId`。保存结果不明时先读取并比较权威状态，再决定如何处理。过期替换请求不会自动重试。

状态包含工作区和项目名称、分组关联、布局、阅读位置、可选的上次会话 ID，以及显式保存的可选文本草稿。逻辑组织关系不会授予文件访问权限。运行层校验会话引用的当前可见性。状态省略文件路径、消息历史、图片、记忆笔记、待执行操作、队列和凭据。保存偏好需要主动开启，保存草稿前另行确认并说明草稿以本地明文留存。清除后，已保存状态不再出现在逻辑视图中。

状态对象的紧凑 UTF-8 JSON 编码最多 32 KiB。最多保存 32 个工作区、合计 128 个项目、256 条分组关联、64 条阅读位置和 16 份草稿。名称和保存的标识非空白，不含控制字符，最多占 128 个 UTF-8 字节。工作区 ID 与项目 ID 在各自列表内唯一，分组关联、位置和草稿在各自列表中每个会话最多一条。分组关联引用有效工作区，指定项目须属于该工作区。草稿绑定会话，正文为最多 8,192 字节的非空白文本。阅读偏移量可为负，绝对值至多 1,000,000 像素。侧栏宽度为 210–400 像素，正文宽度为 540–960 像素。侧栏位置为 `left` 或 `right`，排序为 `recent` 或 `title`，发送快捷键为 `enter` 或 `modifier-enter`。

### 领域错误

公共错误类别放在 `error.code`，下表细分码放在 `error.details.reason`。以下细分码只在调用方已有权限获知目标状态时返回。副作用的不确定状态通过操作回执表达。

| 公共类别             | 细分码                         | 含义                                       |
| -------------------- | ------------------------------ | ------------------------------------------ |
| `invalid_request`    | `invalid_cursor`               | 游标格式错误或与当前查询作用域不匹配       |
| `invalid_request`    | `invalid_answer`               | 合法结构中的回答内容与当前提问不匹配       |
| `not_found`          | `session_missing`              | 获准读取的会话找不到原生记录               |
| `conflict`           | `stale_revision`               | 启动轮次的会话版本已经变化                 |
| `conflict`           | `session_busy`                 | Runtime 持有轮次槽或等待原生租约确认       |
| `conflict`           | `native_session_occupied`      | 原生端明确报告其他客户端持有写权           |
| `conflict`           | `workspace_missing`            | 原工作区引用当前不可用                     |
| `conflict`           | `workspace_changed`            | 已核验工作区和会话绑定不符                 |
| `conflict`           | `stale_turn`                   | 目标轮次已结束或与当前活动轮次不匹配       |
| `conflict`           | `turn_already_completed`       | 已受理的停止未生效，轮次先正常完成         |
| `conflict`           | `interaction_closed`           | 交互已结束、已经消费或不可与该轮次匹配     |
| `conflict`           | `interaction_expired`          | 交互的受理时限已过                         |
| `forbidden`          | `interaction_decision_denied`  | 决定超出当前授权或当前交互允许范围         |
| `unsupported_method` | `agent_capability_unavailable` | 适配器不支持或无法核实该方法要求的原生能力 |
| `unavailable`        | `agent_unavailable`            | 已知支持的原生端当前不可达                 |

## 后台会话活动

协商了 `Session.activity` 的连接会在握手响应中收到 `result.activity`。该数组是 Runtime 缓存中已有轮次的会话快照，沿用按工作区限定的会话订阅可见范围。会话 ID 唯一。获取快照无需扫描原生历史、启动 Agent 或获取写租约。

每项 `SessionActivity` 包含 `sessionId`。已有活动记录还同时包含 `turnId` 和 `status`。可选的 `attention` 为 `approval` 或 `input`，仅用于状态为 `starting`、`running` 或 `stopping` 的轮次。当两种交互同时待处理时优先报告审批。未知或已结束的轮次仍可保留活动记录，省略 `attention`。

Runtime 在同一连接上于握手之后按序推送活动更新。每个事件替换相应会话的活动记录。`data` 中只有 `sessionId` 的事件清除该记录，初始快照中不含清除项。重连后以新握手的活动快照为准。活动事件没有游标、序号、重放或独立订阅。发生队列溢出时，Runtime 关闭连接，客户端可重新获取快照。完整会话订阅沿用原有消息格式和恢复规则。

活动消息仅传递会话 ID、轮次 ID、状态和待处理交互类型。消息不含对话正文、标题、Agent 名称、文件路径或操作参数。

```jsonl
{"kind":"event","event":"Session.activity","data":{"sessionId":"session-a","turnId":"turn-a","status":"running","attention":"approval"}}
{"kind":"event","event":"Session.activity","data":{"sessionId":"session-a"}}
```

## 投影与增量

快照使用以下对象。数组按权威投影顺序排列，空集合用空数组。初始没有轮次时可省略 `turn`，最近一个轮次将保留其最终状态以便重连判定。

| 类型              | 字段                                                                                                                                                                                                               |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `SessionSummary`  | `{sessionId, profileId, agentKind, title, archived, createdAt?, updatedAt?, workspaceId?, workspaceLabel?}`。其中 `agentKind` 为展示用字符串，首个映射为 `"codex"`，不参与鉴权。工作目录显示名依当前查看权限提供   |
| `SessionSnapshot` | `{session: SessionSummary, revision, turn?, interactions: Interaction[], timeline: Timeline}`                                                                                                                      |
| `Turn`            | `{turnId, status, failureCode?}`。只有明确失败且有公开稳定错误码时给出 `failureCode`                                                                                                                               |
| `Timeline`        | `{items: TimelineItem[], earlier}`。`earlier` 可为 `"none"`、`"omitted"` 或 `"unknown"`，分别表示目前窗口已包含所知历史、已知还有前文、当前原生记录不足以确认                                                      |
| `Interaction`     | 共用 `{interactionId, turnId, kind, title, reason?, expiresAt?}`。审批追加 `{kind: "approval", allowedDecisions}`，提问追加 `{kind: "input", questions: Question[]}`                                               |
| `Question`        | `{questionId, prompt, mode, options?}`。模式为 `"free_text"`、`"single_choice"` 或 `"multiple_choice"`。选择模式的 `options` 为 `[{value, label, description?}]`，输入值用选项 `value`。自由文本模式提交一条非空值 |

交互发布前，适配器把原生操作和当前授权允许的决定绑定到内部记录。公布的 `title` 和 `reason` 可供界面解释该意图，和原生结果、上下文凭证及批准条件分开保存。

时间线项目共有 `{itemId, turnId, kind, status, truncated}`。状态 `status` 为 `"streaming"`、`"completed"`、`"failed"`、`"cancelled"` 或在无法确认原生状态时为 `"unknown"`。`truncated` 表示此项目有内容因字节上限而省略。窗口按有界预算取最近可见条目，省略更早项目时通过 `earlier` 如实标示。旧客户端继续使用有界订阅窗口。

| `kind`                                     | 附加字段                                                                                                       |
| ------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| `user` / `assistant` / `reasoning_summary` | `{text}`。推理只显示 Agent 公开摘要                                                                            |
| `plan`                                     | `{text, steps?}`，其中每步为 `{text, status}`，状态可为 `"pending"`、`"running"`、`"completed"` 或 `"unknown"` |
| `tool`                                     | `{title, toolKind, text?, exitCode?}`，`toolKind` 是已规范化字符串。退出码仅在原生提供可核对的应用退出值时发出 |
| `diff`                                     | `{text, pathLabel?}`，路径字段只在当前权限允许时发出                                                           |
| `attachment`                               | `{label, mediaType?}`，首版提供显示占位，无自动获取链接                                                        |
| `unknown`                                  | `{label?}`，由适配器生成，安全展示占位                                                                         |

时间线窗口和实时流共用稳定项目 ID。对同一原生项目，历史和实时映射应一致。窗口、项目正文及输出增量均有 UTF-8 字节预算，只在 Unicode 标量边界截断。构建快照时先为会话、轮次和待处理交互保留预算，再填入时间线。如果最低必要状态仍超预算，返回 `resource_exhausted` 并释放订阅，不把待审批交互静默删掉。Markdown、命令、工具输出、差异和文件引用均是不可信展示数据。

### Agent 报告的模型

客户端可随 `Session.subscribe` 在握手中请求 `Session.model` 投影。运行层仅向请求该投影的客户端在会话快照及其增量中提供两个可选字段：`session.configuredModel` 是原生会话配置，`turn.reportedModel` 是 Agent 明确报告给该轮次的模型。可读会话已有的权限检查仍然适用。两字段均为不超过 128 字节的有界标识，不进入会话列表。访问该投影不触发推理、模型目录读取、原生会话续接或写入。改变投影后从快照恢复；旧客户端的语法不变。

未报告时省略字段，不能用请求的覆盖项、模型目录默认项或另一轮的模型来推断实际使用值。原生记录可在重启后补充证据，但部分 Agent 的历史没有这个字段。代理网关可能转换别名或另行路由，因此 Agent 报告的标识不是后端实际执行模型的证明。这个投影不授权修改模型。

### 较早历史

`Session.history` 需要先协商，并沿用 `Session.subscribe` 的会话可见性检查。使用当前授权的 Profile 和会话绑定。读取不会建立订阅、操作回执或写租约，也不会改变实时投影。请求省略 `operationId`。

把已加载的最早项目 ID 传入 `beforeItemId`。返回值回显会话 ID 和锚点，按时间顺序返回紧邻锚点之前的项目，排除锚点本身。单页的项目 ID 唯一，最多 32 项，项目数组以紧凑 UTF-8 JSON 编码后最多 28 KiB。授权历史中无法找到该锚点时，返回原因为 `stale_revision` 的 `conflict`。调用方可刷新实时快照后选择新的锚点。

`none` 表示已确认到达起点，`omitted` 表示已知还有更早的项目，`unknown` 表示无法确认此页之前的覆盖情况。空页表示当前历史源无法继续交付锚点之前的项目，可能仍有明确省略或覆盖不确定的前文。原生留存和投影上限可能缩短覆盖范围或截断内容。历史源变化时，旧页可能随之变化。客户端将搜索限定在已加载项目，并独立于实时序号与游标管理历史页。

### 实时时间线事件

`Session.changed` 使用 `{kind: "event", event: "Session.changed", subscriptionId, epoch, seq, cursor, data: {sessionId, changes}}`。每个事件表示一次原子提交，`changes` 为由下列已知变体构成的非空数组。提交后游标对应整个数组，数组内变更按顺序应用或整体拒绝。

| `changes[].kind`     | 附加字段与投影效果                                                                                                                                                                                  |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `session_updated`    | `{session: SessionSummary, revision}`，替换摘要及写入版本                                                                                                                                           |
| `turn_set`           | `{turn: Turn, revision}`，替换当前轮次及写入版本                                                                                                                                                    |
| `item_upserted`      | `{item: TimelineItem}`，按 `itemId` 保留原位置并替换，或将此前不存在的项目追加到窗口末尾                                                                                                            |
| `item_text_appended` | `{itemId, text, truncated}`，追加至当前已知且有文本字段的项目，随后更新该项目的截断标记。所指项目缺失时重同步                                                                                       |
| `timeline_trimmed`   | `{itemIds: string[], earlier}`，删除被移出当前窗口的项目并更新历史覆盖标记。磁盘历史保留由原生层决定                                                                                                |
| `interaction_opened` | `{interaction: Interaction}`，在当前轮次添加待处理交互                                                                                                                                              |
| `interaction_closed` | `{interactionId, outcome, operationId?}`，从待处理集合移除。关闭原因是 `"responded"`、`"expired"`、`"withdrawn"` 或 `"unknown"`。`responded` 表示原生请求已经被处置，后续业务效果看轮次或执行端结果 |

当关闭关联已受理的 `Interaction.respond` 时，实时和重放投影均仅向发起该操作的同一已验证主体且当前有权调用 `Operation.get` 查询该操作的订阅者公开 `operationId`。其他主体，以及查询授权缺失、撤销或过期的订阅者，只接收其当前获准查看的关闭状态。事件中始终省略审批决定和提问答案。

序号按事件计，命令响应无需改变序号。可对尚未发布的同一项目变更做有界合并。审批和停止信号无需等待大输出的合并窗口。

- 订阅快照的 `seq` 是已纳入投影的最后一条事件，下一条事件必须连续。接续从客户端已应用游标的下一条开始。服务端用同一权威提交点衔接快照、重放和实时订阅。游标校验绑定会话、代次、投影视图和授权范围。
- 客户端仅在当前会话与订阅内按 `epoch` 和连续 `seq` 应用，已应用事件去重。以任意精度比较规范十进制字符串，绝不通过 JS `Number` 实施序号比较。游标仅在原子应用成功后推进。旧连接迟到或越权的消息不可更改当前视图。
- 运行时切换流的权威代次、游标过期或遇到缺口，从权威源重新同步。客户端不得直接用较新序号盖过缺失变更。必要的早到缓冲有字节、条目和时间上限。用订阅级高水位识别最后一条未送达的事件，具体承载消息留待设计，`Protocol.hello` 不承载该值。高水位只在同一会话、同一权威代次和同一投影视图内比较。缓冲溢出后，在该范围内低于已观察高水位的快照不能解除缺口。切换权威代次或投影视图时，以授权的新快照重建投影，并丢弃旧范围的高水位。
- 无法理解的展示项显示为未知类型，保留空间和序号。会影响状态变更或权限的未知事件需要停止应用并明确要求升级或重同步，禁止默默推进游标。为避免无限重同步，收到同一不可理解状态后须提示兼容性错误。

### 消息示例

用户只读打开一条正在运行的会话。

```json
{
  "kind": "request",
  "requestId": "request-1",
  "method": "Session.subscribe",
  "params": { "sessionId": "session-a" }
}
```

```json
{
  "kind": "response",
  "requestId": "request-1",
  "result": {
    "subscriptionId": "subscription-1",
    "epoch": "epoch-a",
    "seq": "31",
    "cursor": "cursor-31",
    "view": {
      "kind": "snapshot",
      "snapshot": {
        "session": {
          "sessionId": "session-a",
          "profileId": "profile-a",
          "agentKind": "codex",
          "title": "实验会话",
          "archived": false
        },
        "revision": "revision-a",
        "turn": { "turnId": "turn-2", "status": "running" },
        "interactions": [],
        "timeline": {
          "earlier": "none",
          "items": [
            {
              "itemId": "item-7",
              "turnId": "turn-2",
              "kind": "assistant",
              "status": "streaming",
              "truncated": false,
              "text": "验证结果"
            }
          ]
        }
      }
    }
  }
}
```

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "32",
  "cursor": "cursor-32",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "item_text_appended",
        "itemId": "item-7",
        "text": "已就绪。",
        "truncated": false
      }
    ]
  }
}
```

当前轮次发起逐次审批。Runtime 发布待处理交互，随后用户响应，Runtime 返回持久受理回执。

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "33",
  "cursor": "cursor-33",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "interaction_opened",
        "interaction": {
          "kind": "approval",
          "interactionId": "interaction-4",
          "turnId": "turn-2",
          "title": "允许执行本次命令？",
          "allowedDecisions": ["acceptOnce", "decline", "cancel"]
        }
      }
    ]
  }
}
```

```json
{
  "kind": "request",
  "requestId": "request-2",
  "method": "Interaction.respond",
  "operationId": "operation-1",
  "params": {
    "sessionId": "session-a",
    "turnId": "turn-2",
    "interactionId": "interaction-4",
    "response": { "kind": "approval", "decision": "decline" }
  }
}
```

```json
{
  "kind": "response",
  "requestId": "request-2",
  "result": {
    "operationId": "operation-1",
    "status": "accepted",
    "queryUntil": "2026-12-22T18:00:00.000Z",
    "details": {
      "sessionId": "session-a",
      "turnId": "turn-2",
      "interactionId": "interaction-4"
    }
  }
}
```

Runtime 确认原生请求已处置后，向同一主体下有权查询该操作的订阅者投影关闭事件。该订阅者可从事件取得操作标识，并通过 `Operation.get` 查询结果。

```json
{
  "kind": "event",
  "event": "Session.changed",
  "subscriptionId": "subscription-1",
  "epoch": "epoch-a",
  "seq": "34",
  "cursor": "cursor-34",
  "data": {
    "sessionId": "session-a",
    "changes": [
      {
        "kind": "interaction_closed",
        "interactionId": "interaction-4",
        "outcome": "responded",
        "operationId": "operation-1"
      }
    ]
  }
}
```

目标轮次已结束，迟到停止请求被拒绝，未受理操作。

```json
{
  "kind": "request",
  "requestId": "request-3",
  "method": "Turn.stop",
  "operationId": "operation-2",
  "params": { "sessionId": "session-a", "turnId": "turn-1" }
}
```

```json
{
  "kind": "response",
  "requestId": "request-3",
  "error": { "code": "conflict", "details": { "reason": "stale_turn" } }
}
```

## 权限与恢复

- Runtime 用已验证的设备与主体授权决定可见会话、写权限和原生调用。相同主体在已授权客户端之间切换时，沿用 Runtime 记录的有效配置及权限。换端不改变原请求的审批范围。不同设备拥有各自的授权与撤销状态。执行端仍独立裁决工作资源。
- 检查已有操作结果前先完成当前身份、资源授权与有效期校验。相同操作标识和意图可重取结果，不同意图冲突。只有首次受理时才检查写入版本、活动轮次和交互是否可消费，已受理操作的重查避免被其自身引发的状态变化误判成失败。双端不同操作同时竞争时，Runtime 原子受理一个。原生写锁仍需适配器核实。仅在权威端证实未派发且允许用原标识重试时重新送出同一请求。
- 换端后若错过关闭事件且已超出重放窗口，恢复快照只提供当前授权状态。待处理交互消失不能用来推断审批决定或操作结果，快照也不补发关闭事件的 `operationId`。若客户端已持有原操作标识，可在当前权限和查询时限内调用 `Operation.get`。否则只显示当前状态与结果无法确认，禁止根据快照自动重发响应。
- Runtime 与原生进程存活时，客户端恢复观察原轮次。Runtime 重启则先从原生历史和可核验的持久状态重建。无法确认的已派发动作显示结果未知。仅有进程存活、旧 PID 或本地接受记录不足以证明原生调用已完成。恢复首版不迁移工作目录或原生进程。
- 日常诊断仅记录本地脱敏元数据。会话正文、提问答案、命令参数、原生错误原文和凭据不进入普通日志。会话内容按原生持久化及产品明确的本地留存策略处理。撤权关闭相关订阅并拒绝后续控制，是否停止已有任务由独立运行策略决定。
