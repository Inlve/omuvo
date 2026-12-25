# Development guide

See the [contributing guide](../CONTRIBUTING.md) for branch, PR, and commit conventions.

## Setup and first run

Install Git, Node.js 24.22.2, standalone pnpm 12.30.1, rustup, and at least one local CLI, Codex, Claude Code, or Pi. The Node version is pinned in `.node-version` and the pnpm version in the root `package.json` under `packageManager`. Install pnpm directly. rustup selects Rust 1.92.0, Clippy, and rustfmt from `rust-toolchain.toml`.

Run these commands from the root of the task worktree.

```sh
sh scripts/check-worktree.sh
pnpm install --frozen-lockfile
pnpm dev
```

`pnpm dev` builds and opens the desktop workbench. The first launch may download the pinned Electron version. To choose a cache location, set `electron_config_cache` to a writable directory, then run `pnpm --filter @omuvo/desktop exec install-electron`. The Runtime listens on `127.0.0.1` only. Closing the window can leave the Runtime running, and on macOS the Dock can reopen the window. Press Ctrl-C to end the development session.

### Local Agent profiles

The Runtime checks for `codex`, `claude` and `pi` on its own PATH by default. Set `OMUVO_CODEX_EXECUTABLE`, `OMUVO_CLAUDE_EXECUTABLE` or `OMUVO_PI_EXECUTABLE` in the Runtime environment to choose which adapters to load. Configure the model and credentials in the native Agent on the Runtime host. Do not put credentials in launcher arguments, client settings or tracked files.

When multiple profiles are available, select an Agent in the new conversation composer. Existing sessions keep their original Profile. Claude Code uses a restricted text interface. Its CLI option check runs before discovery and does not authenticate or contact a model. Pi uses native RPC with a restricted text interface and the local Pi model configuration. Check the [Claude adapter](../crates/adapters/claude/README.en.md) and [Pi adapter](../crates/adapters/pi/README.en.md) for history limits and setup requirements.

Some local models may take a long time to produce visible text with Claude Code thinking enabled. On macOS or Linux, try `MAX_THINKING_TOKENS=0 pnpm dev` to disable thinking for that launch. Support varies by Claude Code version and model. This leaves native settings untouched, and omuvo keeps the native thinking behavior by default.

Set `OMUVO_RUNTIME_WORKSPACE` to the authorized project directory to load its Claude sessions. The default is the directory where the Runtime starts. The first launch with this version upgrades the private session mapping to include the Profile. Back up the stopped Runtime state before upgrading if you need to run older binaries against it.

### Local model development

On Unix, run `pnpm dev:web:ollama` with Ollama already listening on `127.0.0.1:11434` and the local GGUF model `guoxuter/ov_intent_analysis_sft:v7_q8` installed. Open the printed access link in a dedicated browser profile. The launcher constructs an isolated Web build, Runtime database, and workspace in a private temporary directory. Press Ctrl-C to stop and clean up. It does not install a model, launch Codex, read native history, execute tools, or use cloud fallback.

The development adapter translates the existing local conversation path into bounded, streamed model requests. It uses one model request at a time and keeps short histories in memory. This intent analysis model exercises request and response plumbing; its output can differ from a general-purpose agent.

## Commands

Run `cargo test --locked -p omuvo-runtime adapter_conformance` on Unix with Node.js to check all registered adapters against the [shared lifecycle cases](capabilities.en.md#adapter-process-reuse). The [suite](../crates/runtime/src/adapter_conformance.rs) uses scripted native peers and temporary configuration. It exercises reconnect during a turn, conflicting writes, process reuse, idle release and recovery. Register each new adapter with a fixture that records process launches, holds a turn until signaled and preserves native history. Declare whether releasing a session unloads it from a shared service or retires its dedicated process. Test protocol-specific late events and stop behavior in the adapter crate.

Run `pnpm test:claude` on a Unix desktop with Chrome, Electron and Claude Code installed. This opt-in test runs the native CLI with a temporary home, a loopback model fixture and a scripted Codex peer. It sends two turns from Electron across a reload and checks that both use one Claude process. It switches to Codex, restarts the Runtime, then sends a third turn from Chrome using the original Claude session and Profile. It verifies that both Runtime shutdowns clean up their Claude processes and reports how many model requests reached the fixture. Set `OMUVO_TEST_CLAUDE` to select a trusted local Claude executable. The fixture needs no personal login or live model.

Run `pnpm test:claude-controls` to check opt-in workspace-read approvals with the native CLI and a loopback model. It exercises allow and decline decisions, a read-only client's rejected approval, and out-of-workspace and symlink targets. It checks the native tool result on the fixture model endpoint and the approval and tool state on the client. The test builds and launches Electron and Chrome with temporary settings and test files.

Run `pnpm test:pi` on a Unix desktop with Chrome, the desktop shell and Pi installed. The test uses a temporary Pi configuration and session directory, a loopback model fixture, and a scripted Codex peer. It checks two streamed turns across a desktop reload with one live Pi process. After a Runtime restart, Chrome resumes the same Pi Profile and transcript through a new process. Each model request must contain the expected user messages in order. The original Pi settings must remain intact. Use `OMUVO_TEST_IDLE=1 pnpm test:pi` to also verify idle process exit and recovery within the same Runtime. Set `OMUVO_TEST_PI` to select a trusted local Pi executable. The fixture requires no personal login or live model.

Run `pnpm test:runtime` with Codex on PATH to exercise the Rust server with two controllers and a read-only observer, then restart the Runtime and read native history. This uses a temporary home and a loopback Responses fixture. Run `OMUVO_TEST_IDLE=1 pnpm test:runtime` to also check a second turn after 65 seconds of inactivity. The manual release workflow runs the shorter test on Linux and macOS. The Windows job exercises the Rust suites without the CLI integration.

The [local transport](../packages/contracts/v1/transport.en.md) issues short-lived access links. Keep them out of logs and review comments. Use a dedicated browser profile for Web access. Loopback cookies are shared across ports on the same host. Use a separate private state directory for each test environment.

For workbench changes, start with `pnpm test:workbench` on a graphical Unix workstation with Chrome and Electron installed. It runs the scripted Desktop/Web approval, stale-stop and draft checks and checks workbench organization and memory. It also verifies that normal completion wins a concurrent stop, late Agent events leave the next turn intact, and another controller observes an unconfirmed dispatch without retrying it. These tests run serially with an adapter fixture and temporary state. They need neither Codex nor Ollama.

When checking real local inference, run `pnpm test:web:ollama` with Chrome and the local Ollama model. It covers streaming across two turns and view recovery after reload. For native app-server compatibility, run `pnpm test:desktop-web` with the local Codex CLI installed. The native test uses a loopback model fixture and the suite also runs the scripted Desktop/Web case. These acceptance commands run separately from headless `pnpm verify`. Set `OMUVO_TEST_CHROME` to override the installed Chrome executable.

| Command                                                                                               | Purpose                                                                                       |
| ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| `pnpm dev:web`                                                                                        | Build Web, start the local Runtime, and print a single-use local access link                  |
| `pnpm dev:desktop`                                                                                    | Launch Electron and the local Runtime                                                         |
| `pnpm dev:runtime`                                                                                    | Build Web and start the local Rust Runtime with a single-use access link                      |
| `pnpm dev:runtime:rust`                                                                               | Alias for `pnpm dev:runtime`                                                                  |
| `pnpm dev:worker`                                                                                     | Print Worker capability status and exit                                                       |
| `cargo run --locked -p omuvo-runtime -- --version`, `cargo run --locked -p omuvo-worker -- --version` | Print the Rust binaries' product version                                                      |
| `cargo test --locked -p omuvo-protocol`                                                               | Run Rust protocol unit and shared fixture tests                                               |
| `pnpm --filter @omuvo/protocol test`                                                                  | Run TypeScript-side protocol fixture validation                                               |
| `pnpm --filter @omuvo/client test`                                                                    | Exercise the SDK against deterministic transport faults                                       |
| `pnpm protocol:generate`                                                                              | Regenerate the checked-in v1 TypeScript types and JSON Schema from Rust                       |
| `pnpm protocol:check`                                                                                 | Fail if the checked-in protocol artifacts differ from the generator output                    |
| `pnpm --filter @omuvo/web build`, `pnpm --filter @omuvo/web typecheck`                                | Build Web or type-check the UI and shared packages in isolation                               |
| `pnpm format`                                                                                         | Format the project and Rust source                                                            |
| `pnpm check`                                                                                          | Run the daily formatting, lint, and type checks for TypeScript and Rust                       |
| `pnpm check:full`                                                                                     | Check versions and generated protocol artifacts, then run the daily checks                    |
| `pnpm test:unit`                                                                                      | Run cross-platform unit tests (tooling, JS packages, and Cargo workspace) without native CLIs |
| `pnpm test:integration`                                                                               | Run Codex loopback integration tests                                                          |
| `pnpm test`                                                                                           | Run `pnpm test:unit` and `pnpm test:integration`                                              |
| `pnpm build`                                                                                          | Build Web, the Electron main process, and the Rust workspace                                  |
| `pnpm verify`                                                                                         | Run `pnpm check:full`, tests, and builds in sequence                                          |

PRs and pushes to `main` run `pnpm check:full` and `pnpm test:unit` on Ubuntu with pnpm and Cargo caches. PRs also validate the branch and commit conventions. The [manual release workflow](releases.md) checks version alignment, protocol generation drift, builds, and test suites on Linux, macOS, and Windows.

Both lockfiles are tracked. The first Rust build downloads the dependencies pinned in `Cargo.lock`. Before working offline, run `cargo fetch --locked` to populate the local Cargo cache.

## Workspaces and boundaries

Follow the [capability design](capabilities.en.md) when adding host integrations or Agent actions. Shared UI code consumes operations from `packages/platform` and the session action policy. The Runtime uses `crates/agent-core` to distinguish a Profile's supported actions from the connection's negotiated methods.

| Path                                                                                                                                            | Responsibility                                                                                   |
| ----------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| [apps/web](../apps/web/README.en.md), `apps/desktop`                                                                                            | React and Vite interaction layer and Electron host, built to their respective `dist` directories |
| `packages/ui`, [packages/client](../packages/client/README.en.md), `packages/protocol`                                                          | Shared components, WebSocket SDK, generated control types and strict message validation          |
| `apps/runtime`, `packages/host`                                                                                                                 | Previous TypeScript service and host integration, retained for regression tests                  |
| [crates/runtime](../crates/runtime/README.en.md), [crates/agent-core](../crates/agent-core/README.en.md)                                        | Rust Runtime, session routing and Agent profiles                                                 |
| [Codex](../crates/adapters/codex/README.en.md), [Claude Code](../crates/adapters/claude/README.en.md), [Pi](../crates/adapters/pi/README.en.md) | Native adapters and their capability limits                                                      |
| [crates/worker](../crates/worker/README.en.md), [crates/protocol](../crates/protocol/README.en.md)                                              | Execution entry point and v1 wire types, generation, decoding, and method negotiation            |
| [packages/contracts/v1](../packages/contracts/v1/README.en.md)                                                                                  | Draft protocol and acceptance examples                                                           |
| `tooling`, `.github/workflows`                                                                                                                  | Versioning, quality checks, and the [release workflow](releases.md)                              |

Web and Electron share typed messages through `@omuvo/ui/i18n`. Add new UI text to the Simplified Chinese catalog and provide translations as needed. Unsupported locales and missing translations fall back to Simplified Chinese. Existing coverage includes the welcome screen, new sessions, and connection status. Session content and protocol fields come from their respective data sources.
