# @omuvo/ui

简体中文 · [English](README.en.md)

此包提供桌面端和浏览器共用的品牌标识组件（`BrandMark`、`SignalArt`）、样式与 `@omuvo/ui/i18n` 本地化目录。

`createTranslator` 默认使用简体中文（`zh-CN`）。英语区域设置共用英语目录；未支持的语言或缺失的翻译键自动回退到简体中文。

运行 `pnpm --filter @omuvo/ui test` 验证语言回退逻辑，运行 `pnpm --filter @omuvo/ui typecheck` 检查源码与测试的类型定义。
