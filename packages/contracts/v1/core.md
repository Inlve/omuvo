# omuvo 内部协议 v1 · 公共契约

[English](core.en.md) · 简体中文

状态：设计草案。文中的方法和字段供工程评审，尚未实现或发布。

## 边界

交互层、Runtime、Worker 通过同一套逻辑请求、响应与事件语义交互。本机 IPC 与跨机连接分别处理鉴权、分帧、连接维护和错误映射。会话、轮次、审批由拥有会话的 Runtime 裁决。工作目录、工具执行、密钥使用及实际资源上限由 Worker 裁决。原生 Agent 已有配置、会话所有权和写锁由适配器映射。交互层负责提出操作意图和展示状态。三层同机时也遵循同样的边界。

公共协议使用严格 JSON 编码。Rust 协议 crate 的传输 DTO 与方法定义是字段和类型的唯一可编辑源，生成 TypeScript 和 JSON Schema。业务类型、持久化结构、设备凭据和 Codex 原始负载留在各自边界内。

## 消息与握手

| 逻辑消息   | 必需字段                                                                          | 按方法决定的字段                                                                                  |
| ---------- | --------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| 请求       | `kind: "request"`、`requestId`、`method`、对象 `params`                           | 副作用请求要求信封带 `operationId`。方法在 `params` 中定义目标和并发前置条件                      |
| 成功响应   | `kind: "response"`、原 `requestId`、对象 `result`                                 | 副作用请求的 `result` 为操作对象                                                                  |
| 失败响应   | `kind: "response"`、原 `requestId`、对象 `error`                                  | `error.code` 必需。允许可选 `error.message`（脱敏说明）及错误码专属 `error.details`（结构化对象） |
| 会话流事件 | `kind: "event"`、`event`、`subscriptionId`、`epoch`、`seq`、`cursor`、对象 `data` | 顺序与恢复规则见[会话契约](sessions.md)                                                           |

一次发送尝试使用一个独立的非空字符串 `requestId`。响应恰有 `result` 或 `error`。未能安全读出合法 `requestId` 的坏帧无法形成关联响应，由承载结束该请求或连接。承载可将逻辑字段映射到路径、头部或帧元数据，映射不得改变语义。同一目标同时出现在多个位置时，值必须一致。否则返回 `invalid_request`。

### Protocol.hello

客户端可在 `requestedCapabilities` 中加入 `Agent.profiles` 标记请求可选的 `result.profiles`。该标记不属于可调用方法，也不会进入响应的能力列表。旧服务端可省略该字段。服务端仅在收到标记时返回此字段。列表出现时不能为空，各项包含唯一的 `profileId`、非空 `agentKind` 和非空显示名称 `label`。第一项是新会话的默认 Profile。客户端可通过 `Session.create` 指定 Profile。已绑定的会话继续使用原 Profile。这些字段用于发现配置，不授予操作权限。

独立的 `Agent.profileStatus` 标记用于请求握手和后续[会话列表结果](sessions.md)中的可选字段 `profileStatus: ProfileStatus[]`。服务端只在请求过此标记的连接上返回该字段，旧服务端可以省略。此标记与 `Agent.profiles` 一样，属于发现元数据，不能调用，也不会进入响应的能力列表。

`Session.activity` 标记用于请求可选的 `activity: SessionActivity[]` 快照与后续[后台会话活动事件](sessions.md#后台会话活动)。该标记要求同时启用 `Session.list` 和 `Session.subscribe`。返回空数组表示连接已开启活动事件，当前没有快照条目。省略该字段表示连接没有活动事件流。该标记不进入 `result.capabilities`。

- `params.supportedVersions` 是非空、不重复的协议版本字符串数组，本草案版本为 `"1"`。`params.requestedCapabilities` 是不重复的方法全名数组，可为空。版本和方法全名区分大小写，例如 `Turn.stop` 和 `Operation.get`。`Protocol.hello` 是预协商入口，其他方法均须逐项申请和启用。支持某个版本或同域的另一方法不会自动启用该方法。
- `result.version` 是服务器选择的公共版本。`result.capabilities` 是已请求且在所选版本启用的方法全名子集，元素不重复。只有客户端同时申请某个写方法和 `Operation.get`，且服务端在所选版本均能启用时，服务端才返回该写方法。缺少 `Operation.get` 时，返回列表排除所有写方法。调用未启用的方法返回 `unsupported_method`，不进入业务处理。已启用的方法仍须通过每次请求的权限检查。
- `result.limits.maxControlMessageBytes` 给出接收端未压缩控制 JSON 的 UTF-8 字节上限，为正的安全整数。
- 请求不携带身份、权限或 `operationId`。无公共版本返回 `incompatible_version`，无有效连接身份返回 `unauthenticated`。协商前调用业务方法返回 `handshake_required`。同一已协商上下文重复协商返回 `conflict`，需要新上下文才能切换版本。

```jsonl
{"kind":"request","requestId":"req-1","method":"Protocol.hello","params":{"supportedVersions":["1"],"requestedCapabilities":["Turn.stop","Operation.get"]}}
{"kind":"response","requestId":"req-1","result":{"version":"1","capabilities":["Turn.stop","Operation.get"],"limits":{"maxControlMessageBytes":65536}}}
```

上面是两条独立 JSON 消息。示例字节上限仅用于演示返回形状。握手本身受承载的预协商上限约束。

每项 `ProfileStatus` 包含 `profileId`、`agentKind`、`label`、`available`、`capabilities` 和 `historyUnavailable`。类型和名称须含至少一个非空白字符。允许空数组，每个 Profile ID 最多出现一次。单个 Profile 的能力是当前连接已协商且该 Profile 支持的方法子集，不含重复项，写方法要求同一 Profile 的列表包含 `Operation.get`。不可用的 Profile 保留其身份，能力列表为空。当已知历史源无法提供当前视图所需的历史时，`historyUnavailable` 表示这一情况。可用的 Profile 仍可能读取历史失败。此元数据用于发现配置，每次请求仍须重新核验权限和状态。

只申请 `Turn.stop` 时，服务端仍可完成版本握手。后续调用未启用的 `Turn.stop` 会在业务处理前被拒绝。

```jsonl
{"kind":"request","requestId":"req-no-query","method":"Protocol.hello","params":{"supportedVersions":["1"],"requestedCapabilities":["Turn.stop"]}}
{"kind":"response","requestId":"req-no-query","result":{"version":"1","capabilities":[],"limits":{"maxControlMessageBytes":65536}}}
{"kind":"request","requestId":"req-stop-unavailable","method":"Turn.stop","operationId":"op-unavailable","params":{"sessionId":"session-a","turnId":"turn-a"}}
{"kind":"response","requestId":"req-stop-unavailable","error":{"code":"unsupported_method"}}
```

只有版本 `"1"` 的接收方收到下列请求时，返回明确失败，连接上下文仍未协商。

```jsonl
{"kind":"request","requestId":"req-unsupported","method":"Protocol.hello","params":{"supportedVersions":["2"],"requestedCapabilities":[]}}
{"kind":"response","requestId":"req-unsupported","error":{"code":"incompatible_version"}}
```

已验证连接先协商版本与双方所需能力，之后才可发业务请求。握手协商结果至少包括所选版本、对端认可的能力及消息大小约束。重连重新协商。承载以多个短连接实现时，要求每条业务请求关联仍有效的协商和身份上下文。所选版本和能力属于该连接或访问会话，客户端不得在同一上下文临时切换版本。能力和涉及许可的状态变化通过重新协商或显式拒绝反映。

| 稳定错误类别                                  | 含义与调用方处理                                           |
| --------------------------------------------- | ---------------------------------------------------------- |
| `invalid_request`                             | 格式、取值或前置条件缺失，修正输入                         |
| `handshake_required`                          | 先完成握手                                                 |
| `incompatible_version` / `unsupported_method` | 协商失败或方法不可用，不执行                               |
| `unauthenticated` / `forbidden`               | 身份失效或授权不足，刷新授权上下文                         |
| `not_found`                                   | 获准查询的对象不存在。未授权对象不得因区别响应泄露存在性   |
| `conflict`                                    | 相同操作标识、意图不一致，或领域前置条件失效。先查当前状态 |
| `resource_exhausted`                          | 超出预算。已进入副作用受理流程时仍按操作状态判定           |
| `unavailable`                                 | 暂不可用。写操作先查询原操作状态                           |
| `internal_error`                              | 未知内部错误，仅返回脱敏信息。写操作先查询原操作状态       |
| `operation_expired`                           | 回执已超出查询期限。同一标识仍须拦截，禁止自动重发         |

各领域可细分错误，例如会话忙、原生占用、权限前置条件已过期。机器可读的细分码必须稳定。结果未知属于操作状态，即使收到业务成功响应，查询也可能返回结果未知。

## 请求校验

- JSON 为 UTF-8。控制消息的根对象、成员、枚举与整数遵循方法定义。拒绝不合法的 UTF-8、未配对的代理项、重复键（含转义后重名）、错误形状、尾随数据或超限消息。从原始字节检查，先验证无歧义再进入业务处理。结构使用对象，枚举使用定义的字符串。带副作用入口拒绝未知字段、方法或枚举。
- 缺失、null、零、空串分别定义。精确整数在需要覆盖 64 位时使用规范十进制字符串，接收端校验范围。ID 和不透明游标按字符串传回。不得依赖解析器默认值推得授权，也不得将客户端提交的标识当成身份声明。
- 请求响应只关联一次发送尝试。副作用以业务操作标识进行去重。事件只通过已授权的订阅交付，重连流程另由域契约定义。
- 公共错误携带稳定的机器码和可选脱敏摘要。错误分类由逻辑层定义，承载映射 HTTP 状态、IPC 关闭等。不可凭超时、断线、同名错误或连接恢复推导操作未执行。

## 身份和授权

建立连接时绑定已验证主体、设备及有效权限来源，接收方根据方法、目标和当前策略再次判定。协议握手验证版本和能力，已支持的能力仍需每次授权。权限可撤销，已建立的订阅持续受当前授权约束。撤销之后拒绝新命令并释放不再授权的流，已有任务的停止由独立策略决定。重连或换至有相同授权的界面保留运行时现行配置和任务权限。Worker 接收的委托需限定目标、轮次和实际动作，在产生效果前复核。已有批准只能用于原意图，权限变化或批准过期后失败关闭。

## 副作用与不确定结果

成功受理的写请求统一返回 `{operationId, status, queryUntil, ...}`。其中 `queryUntil` 为服务端 UTC 时间戳，约定为 `YYYY-MM-DDTHH:mm:ss.sssZ`。对象允许方法专属的 `details`，承载相应动作的标识或结果。失败操作须返回适用的 `error` 结构，位于操作对象内部，表示已经受理的操作结果。拒绝受理则直接返回响应信封的 `error`，没有新的操作对象。

| `status`         | 含义                                                             |
| ---------------- | ---------------------------------------------------------------- |
| `accepted`       | 权威端已持久受理，尚未进入可能产生效果的派发窗口                 |
| `inProgress`     | 正在派发或等待可核验的结果                                       |
| `succeeded`      | 已达到该方法规定的成功条件。操作与所指轮次的生命周期独立         |
| `failed`         | 已取得失败证据。重新操作仍需遵守方法、权限及并发限制             |
| `outcomeUnknown` | 可能已产生效果，未取得可信结果。停止自动重发。仍可查询或核实结果 |

常规转换为 `accepted → inProgress → succeeded | failed | outcomeUnknown`。受理后、派发前若经证实未产生效果，可以终结为 `failed`。已有终态无需等待即可随写请求返回。`outcomeUnknown` 只能凭可信查证转为确定结果。客户端不能把 `Turn.stop` 的受理对象显示成轮次已停止。

例如，已获准的新停止请求可先返回 `accepted`。

```jsonl
{"kind":"request","requestId":"req-stop","method":"Turn.stop","operationId":"op-1","params":{"sessionId":"session-a","turnId":"turn-a"}}
{"kind":"response","requestId":"req-stop","result":{"operationId":"op-1","status":"accepted","queryUntil":"2026-12-22T18:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-a"}}}
```

### Operation.get

该方法只读，`params` 恰含 `operationId`，信封不得带 `operationId`。查询发往受理操作的权威服务。按经验证的调用主体检索该服务内的操作标识，不依赖原设备或原订阅。返回前还需复核当前查询权限。存在且可读时返回同一操作对象形状。撤权返回 `forbidden`，无法确认其归属时与不存在同样返回 `not_found`。已确认归属、仍有权查询且详细记录超期时返回 `operation_expired`。查不到记录不足以授权自动重试。只有权威端能在该操作的去重保证内证实无派发且允许原标识重试时才能重送。

```jsonl
{"kind":"request","requestId":"req-2","method":"Operation.get","params":{"operationId":"op-1"}}
{"kind":"response","requestId":"req-2","result":{"operationId":"op-1","status":"outcomeUnknown","queryUntil":"2026-12-22T18:00:00.000Z","details":{"sessionId":"session-a","turnId":"turn-a"}}}
```

以下反例把被查询对象的标识放在写操作信封里，且没有在参数对象指定查询目标。权威端拒绝，原操作状态不变。

```jsonl
{"kind":"request","requestId":"req-3","method":"Operation.get","operationId":"op-1","params":{}}
{"kind":"response","requestId":"req-3","error":{"code":"invalid_request"}}
```

### 受理边界

1. 同一操作的每次尝试有独立请求标识和同一操作标识。权威端按经验证的主体和本服务内唯一的操作标识查找记录，并保存授权资源、方法、目标、预期轮次和经校验后的意图。更换目标会产生意图冲突。请求字段顺序与传输元数据不参与意图比较。
2. 在派发前原子核验权限、版本条件和会话状态，在同一提交边界登记受理。相同操作标识加相同意图返回已记录状态，相同操作标识加不同意图返回冲突。两个不同操作仍由权威端的领域规则裁决。权限复核也适用于读取历史回执。
3. 受理成功与实际结果分别记录。未确认收到结果时，按原操作标识查询。能独立证实已完成的执行只补记结果。已明确未派发且仍可安全执行的操作才允许按原标识重试。派发后失去回执又无可信证据时显示结果未知，禁止自动重发。Runtime 和 Worker 均承担自己的去重责任。
4. 公共协议需显式标示可查验期限或支持范围。客户端只在保证覆盖的期限内尝试查询或重送。服务端保留可拒绝超期重放的证据，或在派发前拒绝超出保证范围的标识。简单删除回执后将旧标识当作新请求会破坏重复执行保证。归档、重启和策略变更均须遵守这一约束。

## 有界传输与本地诊断

控制操作和大流量数据使用独立预算。限制连接数、消息体字节、最大帧、解压后字节、在途字节、队列大小及时间。服务端在分配正文内存前核对可获知的帧长度，并对慢连接施加读取截止时间。控制响应可在大块数据进入系统缓冲前优先调度，同时为正常数据保留公平服务机会。慢观察者超出预算时明确要求恢复或关闭该订阅，任务继续。终端和文件数据流不默默丢弃必要字节。

仅本地保留最小诊断元数据、类型化错误、受控采样和有界日志。隐藏内容、正文、凭据、原生错误堆栈、访问链接和真实工作路径不得出现在普通诊断。导出由用户主动检查、脱敏及批准。产品不自动上传使用统计、遥测、崩溃或执行诊断，也不提供厂商账户。外部 Agent、网络或模型由用户配置，单独记其数据流而不混入产品传输。

## 演进和合并验收

版本协商从双方明确支持的集合选取公共版本，失败返回稳定错误。新能力需宣告才可调用且仍单独验证权限。方法和事件的标识不可复用为其他语义。可忽略的展示字段只增不改，新增权限限制经新能力或独立请求版本启用，旧端拒绝且不得扩大授权地回退。未知事件若可能改变本地业务状态，应触发安全的重同步或宣告不兼容。仅可忽略事件按域文档推进游标。

实现验收须验证两次独立生成相同且提交快照无漂移、生成工具警告经评审、Rust 与 TS 双向正负样例一致、上一发行与候选版本交叉互通或明确拒绝、各承载遵守同一错误和权限语义。严格 JSON 夹具至少包含转义重名键、位置数组、非字符串枚举、整数上溢、缺失和 null、超限/分片、未知授权字段及错误代次。故障场景同时检查实际执行次数和对端资源释放。
