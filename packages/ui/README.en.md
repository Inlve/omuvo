# @omuvo/ui

English · [简体中文](README.md)

This package provides the shared brand components (`BrandMark`, `SignalArt`), styles, and the `@omuvo/ui/i18n` message catalog used by the desktop and Web workbench.

`createTranslator` defaults to Simplified Chinese (`zh-CN`). Regional English locales share the English catalog; unsupported locales and missing keys fall back to Simplified Chinese.

Import `@omuvo/ui/tokens.css` after Tailwind CSS v4. Brand styles also load it for standalone use. Set the resolved theme on `html[data-theme="dark"]` or `html[data-theme="light"]`. Without the attribute the theme defaults to dark.

The brand mark defaults to `--accent-memory`. Migrate overrides from `--accent` to `--omuvo-brand-mark` on `BrandMark` or an ancestor. The old name no longer takes effect.

Use semantic properties such as `--bg-canvas`, `--text-primary` and `--border-focus` or their inline utilities `bg-canvas`, `text-primary` and `border-focus`. Keep palette steps internal. A third layer is reserved for component aliases.

`font-ui` and `font-code` use local Latin variable WOFF2 files from `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono` 6.0.0, with system fallbacks for Chinese, Japanese and Korean. Both SIL OFL 1.1 licenses ship alongside the fonts in `src/fonts/`.

## UI primitives

Import `@omuvo/ui/primitives.css` after the theme. Use named exports from `@omuvo/ui`. The components follow shadcn/ui composition patterns around Radix primitives. Portals inherit the HTML theme.

- `Button` and `IconButton` default to non-submit buttons. Supply an `aria-label` for the latter. `Input`, `Badge` and `ContextChip` pass native attributes through.
- Control `Switch` with `checked` and `onCheckedChange`. Give `Select` and `SegmentedTabs` a `value`, an `onValueChange` handler and `options` with unique nonempty values, labels and optional `disabled` flags. All three require an `aria-label`. Update the controlled value only after accepting a change.
- Give each `DropdownMenu` item a unique `label`, an `onSelect` handler and optionally `disabled`. Pass a focusable element forwarding props and refs as the `trigger` for menus, `Dialog` and `Popover`. Supply a `title` for dialogs. Wrap the same kind of element in `Tooltip` and pass the hint as `content`.
- `TreeRow` accepts `selected`, `onClick` and children such as an Agent `Badge`. Pair `StatusPill` text with a `tone` of `neutral`, `success`, `warning` or `error`. `ContextRing` clamps finite percentages to 0–100 and shows unknown for missing or non-finite values. Constrain the height of `ScrollArea` via `className`.

Run `pnpm --filter @omuvo/ui test` to verify locale fallback, themes, fonts and keyboard interactions. Tests build an offline page in memory and use local Chrome or the executable at `OMUVO_TEST_CHROME`. Run `pnpm --filter @omuvo/ui typecheck` to type-check source and tests.
