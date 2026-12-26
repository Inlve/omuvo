# @omuvo/ui

简体中文 · [English](README.en.md)

此包提供桌面端和浏览器共用的品牌标识组件（`BrandMark`、`SignalArt`）、样式与 `@omuvo/ui/i18n` 本地化目录。

`createTranslator` 默认使用简体中文（`zh-CN`）。英语区域设置共用英语目录；未支持的语言或缺失的翻译键自动回退到简体中文。

在 Tailwind CSS v4 之后导入 `@omuvo/ui/tokens.css`。单独使用品牌组件时，品牌样式也会加载此入口。将解析后的主题写入 `html[data-theme="dark"]` 或 `html[data-theme="light"]`，无属性时默认深色。

品牌标识的默认颜色为 `--accent-memory`。如需覆盖，请将原有的 `--accent` 迁移为 `--omuvo-brand-mark`，在 `BrandMark` 或其祖先元素上设置。旧名称不再生效。

组件使用语义变量 `--bg-canvas`、`--text-primary`、`--border-focus` 或对应的内联工具类 `bg-canvas`、`text-primary`、`border-focus`。基础色阶仅供令牌内部使用，第三层预留给组件别名。

`font-ui` 和 `font-code` 使用来自 `@fontsource-variable/inter` 和 `@fontsource-variable/jetbrains-mono` 6.0.0 的本地拉丁可变 WOFF2 字体，中日韩文字回退到系统字体。两份 SIL OFL 1.1 许可与字体一同存放在 `src/fonts/`。

## 界面原语

在主题之后导入 `@omuvo/ui/primitives.css`。从 `@omuvo/ui` 按名导入组件。组件按 shadcn/ui 的组合方式封装 Radix，弹层通过 Portal 继承 HTML 主题。

- `Button` 和 `IconButton` 默认不提交表单。后者需要 `aria-label`。`Input`、`Badge` 与 `ContextChip` 透传原生属性。
- `Switch` 使用 `checked` 和 `onCheckedChange`。`Select` 与 `SegmentedTabs` 使用 `value`、`onValueChange` 和 `options`，每项提供唯一非空的 `value`、`label` 和可选的 `disabled`。三者都需要 `aria-label`。调用方确认后再更新受控值。
- `DropdownMenu` 的 `items` 提供唯一的 `label`、`onSelect` 和可选的 `disabled`。它与 `Dialog`、`Popover` 都通过 `trigger` 接收可聚焦且透传属性和 ref 的元素。`Dialog` 还需要 `title`。`Tooltip` 以同类元素为子节点，提示文字传给 `content`。
- `TreeRow` 接收 `selected`、`onClick` 和子节点，可用 `Badge` 显示 Agent。`StatusPill` 的 `tone` 支持 `neutral`、`success`、`warning`、`error`，状态文字由调用方提供。`ContextRing` 将有限值限制在 0–100%，缺失或非有限值显示未知。`ScrollArea` 通过 `className` 限制高度。

运行 `pnpm --filter @omuvo/ui test` 验证语言回退、主题、字体和键盘交互。测试使用本机 Chrome 或 `OMUVO_TEST_CHROME` 指定的浏览器，在内存中构建离线页面。运行 `pnpm --filter @omuvo/ui typecheck` 检查源码与测试类型。
