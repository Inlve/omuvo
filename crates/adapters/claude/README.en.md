# Claude Code adapter

English · [简体中文](README.md)

The adapter runs the installed Claude Code CLI with the Runtime host's user configuration and native session IDs. It probes the required CLI flags at startup, without sending a model request. The configured model provider still receives the requests normally. omuvo supplies no provider credentials and does not rewrite Claude Code settings.

This phase supports listing and viewing recent text history, reserving a native session ID, streaming text, stopping a turn, and resuming the exact native session. The adapter keeps a Claude Code child for each active or recently used session. It writes one `stream-json` input at a time on the same open stdin. Runtime release closes and reaps the child, while the native session can be resumed later from disk. The adapter caps itself at eight active turns and sixteen children. It also retires a child after 32 turns or five minutes of inactivity. A created session becomes visible in native history after Claude Code saves the first turn.

Dispatch exposes an interrupt target. The adapter accepts a matching input replay or model frame as start evidence, attaches streamed deltas to the matching API message ID, and requires the input UUID in a terminal result. If the CLI omits terminal identity or the pipe closes before a valid result, the outcome is unknown. The adapter retires that child and never automatically resends a prompt. Stopping an active turn terminates its child; later turns can resume recorded history in a new child. An unsent conversation may be unavailable after a Runtime restart.

Each child uses bare and safe modes, disables slash commands, built-in tools and MCP, and denies permission prompts. The adapter exposes neither tool execution nor approval, and ignores hidden reasoning and child-Agent events. CLI diagnostics and malformed native messages do not enter the client stream. Output size and runtime are bounded. Native CLI telemetry and update opt-outs are applied to the child. Organization-managed Claude Code policies remain under Claude Code's control.

History is a bounded, read-only view of the primary transcripts under `CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`. In-scope records need to identify the same canonical Runtime workspace or a descendant. The adapter uses native UUIDs, skips symbolic transcripts, and does not expose tool inputs, tool results or hidden reasoning. The view omits archives, unsupported content and history beyond its scan and size bounds. Resume rechecks that the existing transcript is for the requested session and bound working directory. The adapter cannot guarantee exclusion against an independent Claude Code client.

Run `cargo test --locked -p omuvo-claude-adapter` with Node.js on Unix for the isolated CLI fixture tests. They cover scoped history and pagination, two prompts in one process, release and restart, late results and deltas, stale stops, and uncertain outcomes.
