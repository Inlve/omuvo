# Pi adapter

English · [简体中文](README.md)

Profile inspection reports the current text-only integration. Native history can show bounded tool status metadata on the active parent chain. Tool arguments and results remain private.

The turn model comes from native assistant messages bound to the user entry, and from the active parent chain in history. Native retries can update the model in the same turn. The adapter does not guess a default when there is no valid report. A name reported by Pi does not establish the backend used by a gateway.

The Runtime starts the installed Pi 1.9.0 CLI in native JSONL RPC mode. Discovery checks that version in a temporary home without a model request. Sending a message uses Pi's configured model and provider on the Runtime host.

The text profile lists and reads native history, reserves new session IDs, streams user-visible assistant text, stops a turn and resumes the exact validated session file. The first prompt starts a session RPC child. After normal completion, the bidirectional channel stays open across turns and client reloads.

Before reuse the adapter checks the session ID, file path, streaming, compaction and queue state. It compares the last entry on disk with the active leaf in the process. A failed check prevents prompt dispatch. Each turn has distinct RPC request IDs. The adapter binds the Runtime turn to Pi's user entry ID before projecting assistant text. It waits for `agent_settled` so Pi can retry after `agent_end`. Stops and failures retire the process. The Runtime blocks conflicting writes on an unconfirmed outcome and never resends automatically.

The Runtime keeps up to eight idle leases, releases the least recently used first and schedules release after 60 seconds of inactivity. The Pi adapter allows up to eight active turns and sixteen children. It retires a child after 32 turns or five minutes of inactivity as a fallback. Release waits for the child to exit. The next prompt resumes the same native file.

The adapter bounds preflight checks and waits up to ten seconds for the prompt RPC acknowledgment. Accepted native progress refreshes a five-minute silence watchdog. Set `OMUVO_TURN_TOTAL_TIMEOUT_SECS` in the Runtime environment to cap total time from prompt dispatch. An unset value or `0` disables the total cap. An abort keeps its own five-second deadline even while progress arrives. A timeout after dispatch retires the child and leaves the outcome unknown.

History includes native version 3 UUID sessions in the default Pi history location or an absolute `PI_CODING_AGENT_SESSION_DIR`. The view is bounded and follows the active parent chain. It exposes user and assistant text. The Runtime restricts paths to its workspace scope, validates exact session files before resuming and rejects symbolic transcripts. Resume obtains the last entry ID from a bounded file tail and requests only entries after that ID. An incomplete tail prevents dispatch. Simultaneous writes by an independent Pi instance are outside the Runtime lease.

If Pi confirms a stop and leaves only a user entry, the Runtime stores the stopped outcome against the verified turn binding. After restart, the session recovers that outcome and can accept new turns. A terminal status in native history takes precedence when available.

The child disables tools, MCP, extensions, skills, prompt templates, themes and context files. Pi's offline flag suppresses its startup network requests. Pi retains its own retry and compaction preferences. omuvo dispatches each prompt once. Sending a message still uses the configured provider, which may be remote. Custom Pi provider or credential configuration runs under Pi's own rules. omuvo keeps raw RPC frames and CLI diagnostics out of its output.

Run `cargo test --locked -p omuvo-pi-adapter` with Node.js on Unix for scoped history, active-branch projection, reuse, stop and disconnect checks against an isolated fixture. Run `cargo test --locked -p omuvo-runtime adapter_conformance` for the shared contract. With the installed Pi and a loopback model fixture, `pnpm test:pi` checks process identity across a client reload and native history after Runtime restart. Use `OMUVO_TEST_IDLE=1 pnpm test:pi` to also verify idle exit and recovery.
