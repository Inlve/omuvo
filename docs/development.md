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

## Commands

Run `pnpm test:runtime` with Codex on PATH to exercise the Rust server with two controllers and a read-only observer, then restart the Runtime and read native history. This uses a temporary home and a loopback Responses fixture. Run `OMUVO_TEST_IDLE=1 pnpm test:runtime` to also check a second turn after 65 seconds of inactivity. Unix CI runs the shorter test as part of `pnpm test`. The Windows job exercises the Rust suites but does not run the CLI integration.

The [local transport](../packages/contracts/v1/transport.en.md) issues short-lived access links. Keep them out of logs and review comments. Use a dedicated browser profile for Web access. Loopback cookies are shared across ports on the same host. Use a separate private state directory for each test environment.

Run `pnpm test:desktop-web` on a graphical Unix workstation with Chrome, Electron and Codex installed. The suite builds the workspace and opens isolated Electron and Chrome profiles with temporary state. It uses the installed Chrome or `OMUVO_TEST_CHROME`. The native CLI uses a loopback model fixture. A scripted adapter provides deterministic approval and stop races. This GUI suite runs separately from headless `pnpm verify`.

| Command                                                                                               | Purpose                                                                                                       |
| ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `pnpm dev:web`                                                                                        | Build Web, start the local Runtime, and print a single-use local access link                                  |
| `pnpm dev:desktop`                                                                                    | Launch Electron and the local Runtime                                                                         |
| `pnpm dev:runtime`                                                                                    | Build Web and start the local Rust Runtime with a single-use access link                                      |
| `pnpm dev:runtime:rust`                                                                               | Alias for `pnpm dev:runtime`                                                                                  |
| `pnpm dev:worker`                                                                                     | Print Worker capability status and exit                                                                       |
| `cargo run --locked -p omuvo-runtime -- --version`, `cargo run --locked -p omuvo-worker -- --version` | Print the Rust binaries' product version                                                                      |
| `cargo test --locked -p omuvo-protocol`                                                               | Run Rust protocol unit and shared fixture tests                                                               |
| `pnpm --filter @omuvo/protocol test`                                                                  | Run TypeScript-side protocol fixture validation                                                               |
| `pnpm --filter @omuvo/client test`                                                                    | Exercise the SDK against deterministic transport faults                                                       |
| `pnpm protocol:generate`                                                                              | Regenerate the checked-in v1 TypeScript types and JSON Schema from Rust                                       |
| `pnpm protocol:check`                                                                                 | Fail if the checked-in protocol artifacts differ from the generator output                                    |
| `pnpm --filter @omuvo/web build`, `pnpm --filter @omuvo/web typecheck`                                | Build Web or type-check the UI and shared packages in isolation                                               |
| `pnpm format`                                                                                         | Format the project and Rust source                                                                            |
| `pnpm check`                                                                                          | Check versions, protocol generation drift, formatting, static analysis, types, and Rust compilation readiness |
| `pnpm test`                                                                                           | Run tooling, protocol, language fallback, Codex loopback integration, and Cargo tests                         |
| `pnpm build`                                                                                          | Build Web, the Electron main process, and the Rust workspace                                                  |
| `pnpm verify`                                                                                         | Run checks, tests, and builds in sequence                                                                     |

Both lockfiles are tracked. The first Rust build downloads the dependencies pinned in `Cargo.lock`. Before working offline, run `cargo fetch --locked` to populate the local Cargo cache. CI checks protocol generation drift and both language test suites on Linux, macOS, and Windows. It also runs the real Codex CLI against a loopback model fixture in isolated directories on Linux and macOS, with no account or live model calls.

## Workspaces and boundaries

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
