# 开发指南

简体中文 · [English](development.en.md)

分支、PR 和提交规范见[贡献指南](../CONTRIBUTING.md)。

## 环境与首次运行

准备 Git、Node.js 24.22.2、独立 pnpm 12.30.1、rustup 和本机 Codex CLI。Node 版本由 `.node-version` 固定，pnpm 版本见根 `package.json` 的 `packageManager`。直接安装 pnpm。rustup 按 `rust-toolchain.toml` 选用 Rust 1.92.0、Clippy 和 rustfmt。

从任务 Git worktree 的根目录运行以下命令。

```sh
sh scripts/check-worktree.sh
pnpm install --frozen-lockfile
pnpm dev
```

`pnpm dev` 构建并打开桌面工作台。首次启动可能下载锁定版本的 Electron。如需指定缓存位置，将 `electron_config_cache` 设为可写目录，然后运行 `pnpm --filter @omuvo/desktop exec install-electron`。运行层仅监听 `127.0.0.1`。关闭窗口后运行层仍可继续运行，macOS 可从 Dock 重开窗口。按 Ctrl-C 结束开发会话。

## 常用命令

| 命令                                                                                                  | 用途                                                          |
| ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| `pnpm dev:web`                                                                                        | 构建 Web 并启动本机 Runtime，输出仅供本机使用的一次性访问链接 |
| `pnpm dev:desktop`                                                                                    | 启动 Electron 与本机 Runtime                                  |
| `pnpm dev:runtime`                                                                                    | 单独启动 TypeScript 会话服务                                  |
| `pnpm dev:runtime:rust`、`pnpm dev:worker`                                                            | 运行 Rust 入口，输出能力状态后退出                            |
| `cargo run --locked -p omuvo-runtime -- --version`、`cargo run --locked -p omuvo-worker -- --version` | 查看 Rust 二进制的产品版本                                    |
| `cargo test --locked -p omuvo-protocol`                                                               | 运行 Rust 协议 crate 的单元测试                               |
| `pnpm --filter @omuvo/web build`、`pnpm --filter @omuvo/web typecheck`                                | 单独构建或检查交互层及共享包类型                              |
| `pnpm format`                                                                                         | 格式化项目和 Rust 源码                                        |
| `pnpm check`                                                                                          | 检查版本、格式、静态分析、类型和 Rust 构建准备情况            |
| `pnpm test`                                                                                           | 执行工具、语言回退、Codex 回环集成与 Cargo 测试               |
| `pnpm build`                                                                                          | 构建 Web、Electron 主进程及 Rust 工作区                       |
| `pnpm verify`                                                                                         | 串行执行检查、测试和构建                                      |

两个锁文件均纳入版本控制。CI 使用隔离目录，在 Linux 和 macOS 运行真实 Codex CLI 与本机回环模型夹具，无需账户或实际模型调用。Windows 运行构建、静态检查、工程工具、语言与 Rust 测试。

## 工作区与边界

| 路径                                                                                                       | 职责                                                                                             |
| ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| [apps/web](../apps/web/README.md)、`apps/desktop`                                                          | React + Vite 交互层和 Electron 宿主，分别输出到各自的 `dist`                                     |
| `packages/ui`、`packages/client`、`packages/protocol`                                                      | 共享组件、本机 HTTP/SSE 客户端与[现行协议](../packages/contracts/conversations.md)类型及响应校验 |
| `apps/runtime`、`packages/host`                                                                            | 现有会话服务、Codex 原生进程适配及本机配置与鉴权                                                 |
| [crates/runtime](../crates/runtime/README.md)、[crates/adapters/codex](../crates/adapters/codex/README.md) | Rust 运行层与 Codex 适配边界                                                                     |
| [crates/worker](../crates/worker/README.md)、[crates/protocol](../crates/protocol/README.md)               | 执行层入口及 v1 方法协商                                                                         |
| [packages/contracts/v1](../packages/contracts/v1/README.md)                                                | 后续协议草案及验收样例                                                                           |
| `tooling`、`.github/workflows`                                                                             | 版本、质量与[发布工作流](releases.md)                                                            |

Web 和 Electron 共享 `@omuvo/ui/i18n` 的类型化消息目录。新增界面文案先加入简体中文目录，再按需提供译文。未支持的语言和缺少译文的消息回退到简体中文。现有语言覆盖欢迎页、新会话和连接状态。会话内容和协议字段来自各自的数据源。
