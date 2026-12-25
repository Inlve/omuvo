# @omuvo/ui

English · [简体中文](README.md)

This package provides the shared brand components (`BrandMark`, `SignalArt`), styles, and the `@omuvo/ui/i18n` message catalog used by the desktop and Web workbench.

`createTranslator` defaults to Simplified Chinese (`zh-CN`). Regional English locales share the English catalog; unsupported locales and missing keys fall back to Simplified Chinese.

Run `pnpm --filter @omuvo/ui test` to verify locale fallback behavior, and `pnpm --filter @omuvo/ui typecheck` to type-check both source and test files.
