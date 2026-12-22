# Development guide

See the [contributing guide](../CONTRIBUTING.md) for branch, PR, and commit conventions.

## Setup and first run

Install Git, Node.js 24.22.2, standalone pnpm 12.30.1, rustup, and the local Codex CLI. The Node version is pinned in `.node-version` and the pnpm version in the root `package.json` under `packageManager`. Install pnpm directly. rustup selects Rust 1.92.0, Clippy, and rustfmt from `rust-toolchain.toml`.

Run these commands from the root of the task worktree.

```sh
sh scripts/check-worktree.sh
pnpm install --frozen-lockfile
pnpm dev
```

`pnpm dev` builds and opens the desktop workbench. The first launch may download the pinned Electron version. To choose a cache location, set `electron_config_cache` to a writable directory, then run `pnpm --filter @omuvo/desktop exec install-electron`. The Runtime listens on `127.0.0.1` only. Closing the window can leave the Runtime running, and on macOS the Dock can reopen the window. Press Ctrl-C to end the development session.

### Local model development

On Unix, run `pnpm dev:web:ollama` with Ollama already listening on `127.0.0.1:11434` and the local GGUF model `guoxuter/ov_intent_analysis_sft:v7_q8` installed. Open the printed access link in a dedicated browser profile. The launcher constructs an isolated Web build, Runtime database, and workspace in a private temporary directory. Press Ctrl-C to stop and clean up. It does not install a model, launch Codex, read native history, execute tools, or use cloud fallback.

The development adapter translates the existing local conversation path into bounded, streamed model requests. It uses one model request at a time and keeps short histories in memory. This intent analysis model exercises request and response plumbing; its output can differ from a general-purpose agent.

## Commands

Run `pnpm test:runtime` with Codex on PATH to exercise the Rust server with two controllers and a read-only observer, then restart the Runtime and read native history. This uses a temporary home and a loopback Responses fixture. Run `OMUVO_TEST_IDLE=1 pnpm test:runtime` to also check a second turn after 65 seconds of inactivity. The manual release workflow runs the shorter test on Linux and macOS. The Windows job exercises the Rust suites without the CLI integration.

The [local transport](../packages/contracts/v1/transport.en.md) issues short-lived access links. Keep them out of logs and review comments. Use a dedicated browser profile for Web access. Loopback cookies are shared across ports on the same host. Use a separate private state directory for each test environment.

For workbench changes, start with `pnpm test:workbench` on a graphical Unix workstation with Chrome and Electron installed. It runs the scripted Desktop/Web approval, stale-stop and draft checks and the workbench organization and memory checks serially. It uses an adapter fixture with temporary state and needs neither Codex nor Ollama.

When checking real local inference, run `pnpm test:web:ollama` with Chrome and the local Ollama model. It covers streaming across two turns and view recovery after reload. For native app-server compatibility, run `pnpm test:desktop-web` with the local Codex CLI installed. The native test uses a loopback model fixture and the suite also runs the scripted Desktop/Web case. These acceptance commands run separately from headless `pnpm verify`. Set `OMUVO_TEST_CHROME` to override the installed Chrome executable.

| Command                                                                                               | Purpose                                                                               |
| ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `pnpm dev:web`                                                                                        | Build Web, start the local Runtime, and print a single-use local access link          |
| `pnpm dev:desktop`                                                                                    | Launch Electron and the local Runtime                                                 |
| `pnpm dev:runtime`                                                                                    | Build Web and start the local Rust Runtime with a single-use access link              |
| `pnpm dev:runtime:rust`                                                                               | Alias for `pnpm dev:runtime`                                                          |
| `pnpm dev:worker`                                                                                     | Print Worker capability status and exit                                               |
| `cargo run --locked -p omuvo-runtime -- --version`, `cargo run --locked -p omuvo-worker -- --version` | Print the Rust binaries' product version                                              |
| `cargo test --locked -p omuvo-protocol`                                                               | Run Rust protocol unit and shared fixture tests                                       |
| `pnpm --filter @omuvo/protocol test`                                                                  | Run TypeScript-side protocol fixture validation                                       |
| `pnpm --filter @omuvo/client test`                                                                    | Exercise the SDK against deterministic transport faults                               |
| `pnpm protocol:generate`                                                                              | Regenerate the checked-in v1 TypeScript types and JSON Schema from Rust               |
| `pnpm protocol:check`                                                                                 | Fail if the checked-in protocol artifacts differ from the generator output            |
| `pnpm --filter @omuvo/web build`, `pnpm --filter @omuvo/web typecheck`                                | Build Web or type-check the UI and shared packages in isolation                       |
| `pnpm format`                                                                                         | Format the project and Rust source                                                    |
| `pnpm check`                                                                                          | Run the daily formatting, lint, and type checks for TypeScript and Rust               |
| `pnpm check:full`                                                                                     | Check versions and generated protocol artifacts, then run the daily checks            |
| `pnpm test`                                                                                           | Run tooling, protocol, language fallback, Codex loopback integration, and Cargo tests |
| `pnpm build`                                                                                          | Build Web, the Electron main process, and the Rust workspace                          |
| `pnpm verify`                                                                                         | Run `pnpm check:full`, tests, and builds in sequence                                  |

PRs and pushes to `main` run `pnpm check` on Ubuntu. PRs also validate the branch and commit conventions. The [manual release workflow](releases.md) checks version alignment, protocol generation drift, builds, and test suites on Linux, macOS, and Windows.

Both lockfiles are tracked. The first Rust build downloads the dependencies pinned in `Cargo.lock`. Before working offline, run `cargo fetch --locked` to populate the local Cargo cache.

## Workspaces and boundaries

Follow the [capability design](capabilities.en.md) when adding host integrations or Agent actions. Shared UI code consumes operations from `packages/platform` and the session action policy. The Runtime uses `crates/agent-core` to distinguish a Profile's supported actions from the connection's negotiated methods.

| Path                                                                                                             | Responsibility                                                                                   |
| ---------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| [apps/web](../apps/web/README.en.md), `apps/desktop`                                                             | React and Vite interaction layer and Electron host, built to their respective `dist` directories |
| `packages/ui`, [packages/client](../packages/client/README.en.md), `packages/protocol`                           | Shared components, WebSocket SDK, generated control types and strict message validation          |
| `apps/runtime`, `packages/host`                                                                                  | Previous TypeScript service and host integration, retained for regression tests                  |
| [crates/runtime](../crates/runtime/README.en.md), [crates/adapters/codex](../crates/adapters/codex/README.en.md) | Rust runtime and Codex adapter boundaries                                                        |
| [crates/worker](../crates/worker/README.en.md), [crates/protocol](../crates/protocol/README.en.md)               | Execution entry point and v1 wire types, generation, decoding, and method negotiation            |
| [packages/contracts/v1](../packages/contracts/v1/README.en.md)                                                   | Draft protocol and acceptance examples                                                           |
| `tooling`, `.github/workflows`                                                                                   | Versioning, quality checks, and the [release workflow](releases.md)                              |

Web and Electron share typed messages through `@omuvo/ui/i18n`. Add new UI text to the Simplified Chinese catalog and provide translations as needed. Unsupported locales and missing translations fall back to Simplified Chinese. Existing coverage includes the welcome screen, new sessions, and connection status. Session content and protocol fields come from their respective data sources.
