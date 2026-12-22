# Interaction layer

[简体中文](README.md) · English

The desktop window and browser share the same React and TypeScript interface. Vite builds this layer to `apps/web/dist`. See the [development guide](../../docs/development.en.md) for build and type-check commands.

- The session sidebar fetches summaries of local Codex sessions one page at a time. Search covers loaded sessions. Previewing a session reads its state; sending a message asks the Runtime to resume it.
- The timeline shows user and agent messages, public reasoning summaries, plans, tool calls, and tool output. Markdown supports tables and code highlighting. Images appear as text placeholders and links as text to avoid loading external resources.
- Send, stop, approval, and answer requests go through the same-origin API. The browser reestablishes its SSE subscription after a disconnect and consumes the latest snapshot. The UI does not resend the previous action.
- Drafts stay in the open interface. The URL holds the current session ID so a refresh can return to that session.

The UI calls the [current local conversation API](../../packages/contracts/conversations.en.md) through `@omuvo/client`. The shared protocol package defines and validates API projections. The `@omuvo/ui` package supplies brand components. The Runtime manages native session permissions, agent execution, and task lifecycle.

Desktop and Web share catalogs through `@omuvo/ui/i18n`. Add UI message keys to the Simplified Chinese catalog first and supply translations as needed. English locales share one catalog. Unsupported languages and missing translations fall back to Simplified Chinese. The interface currently uses Simplified Chinese, with the welcome screen, new sessions, and connection state wired into the catalog. The Electron startup check reads a state identifier independent of displayed text.
