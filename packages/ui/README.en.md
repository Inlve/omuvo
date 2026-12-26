# @omuvo/ui

English · [简体中文](README.md)

This package provides the shared brand components (`BrandMark`, `SignalArt`), styles, and the `@omuvo/ui/i18n` message catalog used by the desktop and Web workbench.

`createTranslator` defaults to Simplified Chinese (`zh-CN`). Regional English locales share the English catalog; unsupported locales and missing keys fall back to Simplified Chinese.

Import `@omuvo/ui/tokens.css` after Tailwind CSS v4. Brand styles also load it for standalone use. Set the resolved theme on `html[data-theme="dark"]` or `html[data-theme="light"]`. Without the attribute the theme defaults to dark. The existing `--accent` override still controls the brand mark.

Use semantic properties such as `--bg-canvas`, `--text-primary` and `--border-focus` or their inline utilities `bg-canvas`, `text-primary` and `border-focus`. Keep palette steps internal. A third layer is reserved for component aliases.

`font-ui` and `font-code` use local Latin variable WOFF2 files from `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono` 6.0.0, with system fallbacks for Chinese, Japanese and Korean. Both SIL OFL 1.1 licenses ship alongside the fonts in `src/fonts/`.

Run `pnpm --filter @omuvo/ui test` to verify locale fallback, themes and fonts, and `pnpm --filter @omuvo/ui typecheck` to type-check both source and test files.
