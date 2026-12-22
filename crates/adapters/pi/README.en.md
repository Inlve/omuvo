# Pi adapter

English · [简体中文](README.md)

The Runtime starts the installed Pi 1.9.0 CLI in native JSONL RPC mode. Discovery checks that version in a temporary home without a model request. Sending a message uses Pi's configured model and provider on the Runtime host.

The text profile lists and reads native history, reserves new session IDs, streams user-visible assistant text, stops a turn and resumes the exact validated session file. Each active turn gets a child process, with eight concurrent children at most. The adapter binds the Runtime turn to Pi's user entry ID before projecting assistant text. It waits for Pi's settled event and child exit. The Runtime holds the session on an unconfirmed outcome.

History includes native version 3 UUID sessions in the default Pi history location or an absolute `PI_CODING_AGENT_SESSION_DIR`. The view is bounded and follows the active parent chain. It exposes user and assistant text. The Runtime restricts paths to its workspace scope, validates exact session files before resuming and rejects symbolic transcripts. Resume obtains the last entry ID from a bounded file tail and requests only entries after that ID. An incomplete tail prevents dispatch. Simultaneous writes by an independent Pi instance are outside the Runtime lease.

The child disables tools, MCP, extensions, skills, prompt templates, themes and context files. Pi's offline flag suppresses its startup network requests. Pi retains its own retry and compaction preferences. omuvo dispatches each prompt once. Sending a message still uses the configured provider, which may be remote. Custom Pi provider or credential configuration runs under Pi's own rules. omuvo keeps raw RPC frames and CLI diagnostics out of its output.

Run `cargo test --locked -p omuvo-pi-adapter` with Node.js on Unix for scoped history, active-branch projection, stop and disconnect checks against an isolated fixture. The product acceptance uses the installed Pi with a loopback-only model fixture.
