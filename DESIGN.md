# DESIGN.md — omuvo Precision Engineering Cockpit Design System (v2.3)

## 1. 设计定位与核心美学 (Design Philosophy)

omuvo 是一款桌面端多 Agent 工程工作台（三面板布局 + 上/左/下极窄外框栏），每个会话绑定单一 Agent，支持多会话并行与跨工作区组织。
视觉定位为 **“精密工程驾驶舱”（Precision Engineering Cockpit）**：

- **读写分离 · 输入框上方交互停靠区（Composer-Docked Interaction Stack）**：
  - 上方对话文档流（Reading Zone）只承担**按时间阅读**：用户微气泡、Agent Markdown 回复、代码块、折叠 `ToolCallBlock` 以及**已处理完毕**的一行历史记录。
  - 所有**当前活跃的 Agent 交互与执行进度**集中停靠在底部输入框正上方（Action Zone，由上至下紧密堆叠）：`PlanStepsTray`（计划/分步任务）→ `ActiveInteractionTray`（当前待处理的 `QuestionCard` / `ApprovalCard` / `UnknownWriteCard`）→ `DockedComposer` → `ComposerSessionBar`。这样滚动查阅历史消息时，决策与进度始终锚定在操作热区附近；提交或批准后从停靠区收起，并在对话流留下紧凑单行审计记录。
- **无边框色阶分隔（Borderless Surface-Contrast Seams）**：主要结构面板之间以及对话流与底部交互停靠区之间**不画常驻 1px 边线**（`border: none`），而是通过清晰的 L0 / L1 / L2 / L3 及 `--bg-input` / `--bg-elevated` 底色梯度自然区分；可拖拽分隔手柄默认透明，仅悬停/拖拽时高亮 `--border-focus`。仅内部组件边界保留克制的 `1px` 发丝细边。
- **外框一体化 + 三面板骨架**：上（36px）/ 左（44px）/ 下（24px）共用 `--bg-chrome`；左右辅栏 `--bg-sidebar`；中主画布 `--bg-canvas`；代码与日志 `--bg-terminal`；右侧检查器默认收起、按需展开。
- **非对称对话区分 + 双字体混排 + 双层梯度 Token**：用户消息靠右中性微气泡，Agent 回复靠左通栏文档流；正文无衬线、元数据强制等宽 + `tabular-nums`；借鉴 Ant Design 分层理念，`[data-theme="dark"]` 与 `[data-theme="light"]` 键名 100% 对称。

### 严禁事项 (Strict Anti-Patterns)

1. **禁止将活跃提问卡、待审批卡或执行计划埋进滚动消息流中间**（必须停靠在输入框正上方；已处理的历史记录才以一行摘要留在流中）。
2. **禁止 Agent 回复使用聊天气泡**；仅用户消息允许靠右使用克制中性微气泡（严禁高饱和彩色气泡）。
3. **禁止在主结构面板之间或对话流与输入框之间画常驻 1px 边线**。
4. **禁止使用嵌入式大圆角画布**（面板本身保持 `0px` 直角）。
5. **禁止滥用彩色、渐变、硬编码颜色值、过度留白或远程 CDN 字体/图片**。

---

## 2. 双层梯度 Token 系统 (`tokens.css`)

```css
:root {
  --topbar-height: 36px;
  --rail-width: 44px;
  --statusbar-height: 24px;
  --composer-sessionbar-height: 24px;
  --composer-min-height: 88px;
  --panel-header-height: 36px;
  --row-height-compact: 28px;
  --font-sans:
    Inter, -apple-system, BlinkMacSystemFont, 'PingFang SC', 'Microsoft YaHei', sans-serif;
  --font-mono: 'Geist Mono', 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace;
  --ease-out-expo: cubic-bezier(0.16, 1, 0.3, 1);
  --duration-fast: 120ms;
  --duration-normal: 160ms;
}

[data-theme='dark'] {
  --neutral-0: #08080a;
  --neutral-1: #09090b;
  --neutral-2: #0d0e12;
  --neutral-3: #14161b;
  --neutral-4: #1a1d24;
  --neutral-5: #1f222a;
  --neutral-6: #2a2d36;
  --neutral-7: #434752;
  --neutral-8: #5d6270;
  --neutral-9: #8f95a3;
  --neutral-10: #cfd3dc;
  --neutral-11: #f0f1f4;

  --green-1: rgba(34, 197, 94, 0.1);
  --green-5: rgba(34, 197, 94, 0.28);
  --green-6: #22c55e;
  --green-7: #4ade80;
  --amber-1: rgba(245, 158, 11, 0.1);
  --amber-5: rgba(245, 158, 11, 0.28);
  --amber-6: #f59e0b;
  --amber-7: #fbbf24;
  --red-1: rgba(239, 68, 68, 0.1);
  --red-5: rgba(239, 68, 68, 0.28);
  --red-6: #ef4444;
  --red-7: #f87171;
  --indigo-1: rgba(99, 102, 241, 0.12);
  --indigo-5: rgba(99, 102, 241, 0.3);
  --indigo-6: #6366f1;
  --indigo-7: #818cf8;

  --bg-terminal: var(--neutral-0);
  --bg-chrome: var(--neutral-1);
  --bg-sidebar: var(--neutral-2);
  --bg-canvas: var(--neutral-3);
  --bg-input: var(--neutral-4);
  --bg-user-bubble: var(--neutral-5);
  --bg-elevated: var(--neutral-5);
  --bg-hover: rgba(255, 255, 255, 0.045);
  --bg-active: rgba(255, 255, 255, 0.085);
  --bg-selected: rgba(255, 255, 255, 0.07);
  --border-hairline: rgba(255, 255, 255, 0.07);
  --border-subtle: rgba(255, 255, 255, 0.05);
  --border-default: rgba(255, 255, 255, 0.11);
  --border-focus: rgba(255, 255, 255, 0.28);
  --text-primary: var(--neutral-11);
  --text-secondary: var(--neutral-9);
  --text-muted: var(--neutral-8);
  --accent-running: var(--green-6);
  --accent-pending: var(--amber-6);
  --accent-error: var(--red-6);
  --accent-memory: var(--indigo-6);
  --accent-diff-add-bg: var(--green-1);
  --accent-diff-del-bg: var(--red-1);
  --shadow-elevated: 0 12px 32px rgba(0, 0, 0, 0.55);
  --scrollbar-thumb: rgba(255, 255, 255, 0.14);
}

[data-theme='light'] {
  --neutral-0: #ebedf1;
  --neutral-1: #f2f4f7;
  --neutral-2: #f5f6f9;
  --neutral-3: #ffffff;
  --neutral-4: #f2f4f8;
  --neutral-5: #ffffff;
  --neutral-6: #e2e5ec;
  --neutral-7: #c5cad6;
  --neutral-8: #8b91a0;
  --neutral-9: #525866;
  --neutral-10: #2b2f38;
  --neutral-11: #111318;

  --green-1: rgba(22, 163, 74, 0.1);
  --green-5: rgba(22, 163, 74, 0.26);
  --green-6: #16a34a;
  --green-7: #15803d;
  --amber-1: rgba(217, 119, 6, 0.1);
  --amber-5: rgba(217, 119, 6, 0.26);
  --amber-6: #d97706;
  --amber-7: #b45309;
  --red-1: rgba(220, 38, 38, 0.09);
  --red-5: rgba(220, 38, 38, 0.24);
  --red-6: #dc2626;
  --red-7: #b91c1c;
  --indigo-1: rgba(79, 70, 229, 0.1);
  --indigo-5: rgba(79, 70, 229, 0.26);
  --indigo-6: #4f46e5;
  --indigo-7: #4338ca;

  --bg-chrome: var(--neutral-0);
  --bg-terminal: var(--neutral-1);
  --bg-sidebar: var(--neutral-2);
  --bg-canvas: var(--neutral-3);
  --bg-input: var(--neutral-4);
  --bg-user-bubble: var(--neutral-4);
  --bg-elevated: var(--neutral-5);
  --bg-hover: rgba(15, 17, 21, 0.04);
  --bg-active: rgba(15, 17, 21, 0.08);
  --bg-selected: rgba(15, 17, 21, 0.065);
  --border-hairline: rgba(15, 17, 21, 0.09);
  --border-subtle: rgba(15, 17, 21, 0.06);
  --border-default: rgba(15, 17, 21, 0.14);
  --border-focus: rgba(15, 17, 21, 0.34);
  --text-primary: var(--neutral-11);
  --text-secondary: var(--neutral-9);
  --text-muted: var(--neutral-8);
  --accent-running: var(--green-6);
  --accent-pending: var(--amber-6);
  --accent-error: var(--red-6);
  --accent-memory: var(--indigo-6);
  --accent-diff-add-bg: var(--green-1);
  --accent-diff-del-bg: var(--red-1);
  --shadow-elevated: 0 10px 28px rgba(15, 17, 21, 0.12);
  --scrollbar-thumb: rgba(15, 17, 21, 0.16);
}
```

---

## 3. 输入框上方交互停靠区规范（Composer-Docked Interaction Stack）

底部停靠容器（`flex-shrink: 0; border-top: none; padding: 0 16px 6px; display: flex; flex-direction: column; gap: 6px;`）自上而下固定顺序：

1. **`PlanStepsTray`（计划/分步任务托盘）**：
   - 折叠态：单行 `28px` 胶囊条（`--bg-elevated`，`1px solid var(--border-subtle)`，`6px` 圆角），展示 `▸ 执行计划 · 3/4 · 当前步骤名` 与 6px 运行状态点。
   - 展开态：顶部 `28px` 标题栏 + 紧凑 `22px` 步骤行（`✓` 已完成 / `●` 当前进行或等待确认 / `○` 待执行）。
2. **`ActiveInteractionTray`（当前待处理交互）**：
   - **`ApprovalCard`**：`1px --border-default` + 左侧 `2px --accent-pending` 指示条，中性 `拒绝` + 单色 `批准本次`。
   - **`QuestionCard`**：`1px --border-default` + 左侧 `2px --border-focus` 指示条，单选/多选行 + 自定义输入框 + `跳过` / `提交选择`。
   - **`UnknownWriteCard`**：`1px --amber-5` + `--amber-1` 极淡底，提示已锁定冲突写入并提供 `核查状态` / `确认继续`。
3. **`DockedComposer`**：`min-height: 88px`、`--bg-input`、`8px` 圆角、左下 `+` 附件图标、右下 `26px × 26px` 圆形单色 `↑` 发送按钮。
4. **`ComposerSessionBar`**：紧贴输入框正下方 `24px` 极窄栏，无边框，`11px` 等宽；左 `[主机图标] MacBook Pro · Agent ⌄ · Model ⌄ · 思考: 高 ⌄`，右 `14px × 14px` 圆形 SVG 上下文进度环 + 百分比。

---

## 4. 其余核心组件契约

- **WorkbenchShell**：统一外框三窄栏（顶 36px / 左 44px / 全局底 24px）+ 三阶底色无常驻边线的三面板骨架；严格锁死 `1440×900`。
- **TreeRow**：`28px` 高、树形引导线、`6px` 状态点 + 标题 + 等宽 Agent 徽章。
- **UserBubble / StreamMessage / ToolCallBlock / TurnAnchorRail**：用户靠右中性微气泡；Agent 靠左通栏文档流；工具调用 `28px` 折叠条；右缘 `5px` 圆点锚点。
- **WelcomeCanvas / Dialog / Form / ReconnectBanner**：沿用 v2.2 规范。
- **圆角纪律**：面板 `0px`；列表项/按钮/徽章/托盘条 `4px`–`6px`；输入框/气泡/弹窗 `8px`；发送主按钮 `9999px`（圆形）。
