# omuvo

本地优先的 Agent 工作台。桌面与浏览器共用 React 界面。当前本机会话由 TypeScript Runtime 驱动本机 Codex。Rust 运行层和执行层提供可编译的独立入口，服务能力按实现进度开放。

## 首次运行

准备 Git、Node.js 24.22.2、独立 pnpm 12.30.1、rustup 及本机 Codex CLI。Node 版本见 `.node-version`，pnpm 版本见根 `packageManager`。直接安装 pnpm 即可。rustup 按 `rust-toolchain.toml` 选用 Rust 1.92.0、Clippy 和 rustfmt。

从独立 Git worktree 根目录执行以下命令。

```sh
sh scripts/check-worktree.sh
pnpm install --frozen-lockfile
pnpm dev
```

`pnpm dev` 构建并打开桌面工作台。首次桌面启动可能下载锁定版本的 Electron。需要指定缓存位置时，将 `electron_config_cache` 指向可写目录并运行 `pnpm --filter @omuvo/desktop exec install-electron`。运行层仅监听 127.0.0.1。关闭窗口后运行层仍可继续运行，macOS 可从 Dock 重新打开。按 Ctrl-C 结束开发会话。

| 命令                                       | 用途                                                            |
| ------------------------------------------ | --------------------------------------------------------------- |
| `pnpm dev:web`                             | 构建 Web 并启动带一次性访问链接的本机 Runtime，链接只供本机使用 |
| `pnpm dev:desktop`                         | 启动 Electron 与本机 Runtime                                    |
| `pnpm dev:runtime`                         | 单独启动现有 TypeScript 会话服务                                |
| `pnpm dev:runtime:rust`、`pnpm dev:worker` | 独立运行 Rust 入口，输出能力状态后退出                          |
| `pnpm format`                              | 格式化项目和 Rust 源码                                          |
| `pnpm check`                               | 版本、格式、静态检查、严格类型检查和 Rust 检查                  |
| `pnpm test`                                | 工程工具、语言回退、真实 Codex 回环集成测试及 Cargo 测试        |
| `pnpm build`                               | 构建 Web、Electron 主进程及 Rust 工作区                         |
| `pnpm verify`                              | 串行执行检查、测试和构建                                        |

## 工作区与边界

| 路径                                                                                                 | 职责                                                                                            |
| ---------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| [apps/web](apps/web/README.md) 和 `apps/desktop`                                                     | React + Vite 交互层及 Electron 宿主，分别输出至各自 dist                                        |
| `packages/ui`、`packages/client`、`packages/protocol`                                                | 共享组件、本机 HTTP/SSE 客户端、[现行协议](packages/contracts/conversations.md)的类型与响应校验 |
| `apps/runtime`、`packages/host`                                                                      | 现有会话服务与 Codex 原生进程适配，沿用本机配置与鉴权                                           |
| [crates/runtime](crates/runtime/README.md)、[crates/adapters/codex](crates/adapters/codex/README.md) | Rust 会话权威与原生驱动边界                                                                     |
| [crates/worker](crates/worker/README.md)、[crates/protocol](crates/protocol/README.md)               | 执行层入口及 v1 方法协商                                                                        |
| [packages/contracts/v1](packages/contracts/v1/README.md)                                             | 后续协议设计与验收样例，尚未替换当前会话接口                                                    |
| [tooling](docs/releases.md)、`.github/workflows`                                                     | 产品版本、质量与发布流水线                                                                      |

## 提交与验证

每个阶段使用独立 worktree 和任务分支，对应一个面向 `main` 的 PR。一个阶段可以包含多个提交，后续修复推送到同一分支。交付前运行 `pnpm verify`。

在每个新 worktree 安装依赖时，Husky 注册 `pre-commit` 和 `commit-msg`。前者防止直接在 `main` 提交，检查暂存区空白和工作区一致性，并执行 `pnpm check`。后者校验 Conventional Commits 标题，格式为 `type(scope)!: description`，其中 scope 和 `!` 均可省略。例如 `fix(web): preserve draft when switching sessions`。

提交类型支持 `feat`、`fix`、`docs`、`style`、`refactor`、`perf`、`test`、`build`、`ci`、`chore` 和 `revert`。CI 校验 PR 新增的非合并提交，Git 合并提交免检。执行 `git revert` 时将默认标题改为 `revert: <description>`。两个锁文件均纳入版本控制。

CI 使用隔离目录、真实 Codex CLI 和本机模型夹具。无需用户账户或实际模型调用。版本调整与发布见[发布流程](docs/releases.md)和[更新记录](CHANGELOG.md)。

## 国际化

Web 和 Electron 共用 `packages/ui` 中的类型化消息目录。新增的产品界面文案使用共享消息键。默认使用简体中文，缺少译文或语言未支持时回退到简体中文。当前只接入少量代表性文案，会话内容和协议字段由各自的数据源提供。
