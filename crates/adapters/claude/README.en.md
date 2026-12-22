# Claude Code adapter

English · [简体中文](README.md)

The adapter runs the installed Claude Code CLI with the Runtime host's user configuration and native session IDs. It probes the required CLI flags at startup, without sending a model request. The configured model provider still receives the requests normally. omuvo supplies no provider credentials and does not rewrite Claude Code settings.

This phase supports listing and viewing recent text history, reserving a native session ID, streaming text, stopping a turn, and resuming the exact native session. The CLI runs one child per turn, with a per-session write slot and a global active-turn limit. A created session becomes visible in native history after Claude Code saves the first turn. A startup failure or an unconfirmed outcome may leave an unsent conversation unavailable after restart.

Starting the child exposes an interrupt target. An input replay or matching model output supplies evidence that the turn started. The adapter emits typed turn and timeline events, and the Runtime uses terminal evidence to settle the turn. Native history preserves the input UUID supplied by the Runtime when Claude Code records it.

Each child uses bare and safe modes, disables slash commands, built-in tools and MCP, and denies permission prompts. The adapter exposes neither tool execution nor approval, and ignores hidden reasoning and child-Agent events. CLI diagnostics and malformed native messages do not enter the client stream. Output size and runtime are bounded. Native CLI telemetry and update opt-outs are applied to the child. Organization-managed Claude Code policies remain under Claude Code's control.

History is a bounded, read-only view of the primary transcripts under `CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`. In-scope records need to identify the same canonical Runtime workspace or a descendant. The adapter uses native UUIDs, skips symbolic transcripts, and does not expose tool inputs, tool results or hidden reasoning. The view omits archives, unsupported content and history beyond its scan and size bounds. Resume rechecks that the existing transcript is for the requested session and bound working directory. The adapter cannot guarantee exclusion against an independent Claude Code client.

Run `cargo test --locked -p omuvo-claude-adapter` with Node.js on Unix for the isolated CLI fixture tests. They cover scoped history and pagination, session identity across a restart, streamed text, stale stops and unconfirmed outcomes.
