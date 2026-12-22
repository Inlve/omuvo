# Interaction layer

[简体中文](README.md) · English

The desktop window and browser share the same React and TypeScript interface. Vite builds this layer to `apps/web/dist`. See the [development guide](../../docs/development.md) for build and type-check commands.

- The session sidebar fetches summaries of local Codex sessions one page at a time. Search covers loaded sessions. Previewing a session reads its state; sending a message asks the Runtime to resume it.
- The timeline shows user and agent messages, public reasoning summaries, plans, tool calls and output, and available change and attachment metadata. Markdown supports tables and code highlighting. Images and links render as text to avoid fetching external resources.
- Send, stop, approval, and answer requests go through the authenticated same-origin WebSocket. Capability negotiation controls which actions are available. Approvals show only allowed decisions, and question inputs follow their declared mode.
- The SDK joins subscriptions with a snapshot or resumes them from the last applied cursor. Views remain readable during reconnection and writes wait for a live subscription. After querying an inconclusive receipt, users can review the current conversation and explicitly lift the interface restriction. The original operation ID and receipt lookup remain visible until the next write. This action preserves the draft and sends no request. The Runtime continues to decide whether to accept further commands.
- Drafts remain in memory in the open interface. A successful send clears the submitted text if it has not changed. A failed turn restores the submitted text when the draft field is empty. The selected session ID stays in the URL so refreshing restores the session view.

The UI uses the [v1 transport](../../packages/contracts/v1/transport.en.md) through `@omuvo/client`. The shared protocol package defines and validates requests, receipts, and projections. The `@omuvo/ui` package supplies brand components. The Runtime manages native session permissions, agent execution, and task lifecycle.

Desktop and Web share catalogs through `@omuvo/ui/i18n`. Add UI message keys to the Simplified Chinese catalog first and supply translations as needed. English locales share one catalog. Unsupported languages and missing translations fall back to Simplified Chinese. The interface currently uses Simplified Chinese, with the welcome screen, new sessions, and connection state wired into the catalog. The Electron startup check reads a state identifier independent of displayed text.
