# @omuvo/ui

简体中文 · [English](README.en.md)

此包提供桌面端和浏览器共用的品牌标识组件（`BrandMark`、`SignalArt`）、样式与 `@omuvo/ui/i18n` 本地化目录。

`createTranslator` 默认使用简体中文（`zh-CN`）。英语区域设置共用英语目录；未支持的语言或缺失的翻译键自动回退到简体中文。

在 Tailwind CSS v4 之后导入 `@omuvo/ui/tokens.css`。单独使用品牌组件时，品牌样式也会加载此入口。将解析后的主题写入 `html[data-theme="dark"]` 或 `html[data-theme="light"]`，无属性时默认深色。品牌标识仍支持用 `--accent` 覆盖颜色。

组件使用语义变量 `--bg-canvas`、`--text-primary`、`--border-focus` 或对应的内联工具类 `bg-canvas`、`text-primary`、`border-focus`。基础色阶仅供令牌内部使用，第三层预留给组件别名。

`font-ui` 和 `font-code` 使用来自 `@fontsource-variable/inter` 和 `@fontsource-variable/jetbrains-mono` 6.0.0 的本地拉丁可变 WOFF2 字体，中日韩文字回退到系统字体。两份 SIL OFL 1.1 许可与字体一同存放在 `src/fonts/`。

运行 `pnpm --filter @omuvo/ui test` 验证语言回退、主题与字体，运行 `pnpm --filter @omuvo/ui typecheck` 检查源码与测试的类型定义。
