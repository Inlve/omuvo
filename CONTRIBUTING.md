# 贡献指南

简体中文 · [English](CONTRIBUTING.en.md)

一般使用问题参见[获取帮助](SUPPORT.md)。涉及潜在漏洞时，按[安全政策](SECURITY.md)报告。参与讨论和协作时遵守[行为准则](CODE_OF_CONDUCT.md)。

## 分支与阶段交付

- 默认从最新 `main` 创建任务分支及独立 Git worktree。受保护的 `main` 作为同步基线，变更通过 PR 合入。
- 分支使用 `<type>/<kebab-case>`。类型沿用下方提交类型，描述使用小写英文字母、数字和连字符，例如 `docs/community-guidelines` 和 `fix/session-reconnect`。
- 一个阶段对应一个 PR，可以包含一项或多项提交。阶段通过本地验证后，签名提交、普通推送并创建 PR。审查期间的修订继续推送至同一分支。
- PR 通常面向 `main`。若依赖尚未合入的上一阶段，可暂以依赖分支为 PR 目标。依赖合入后，核对目标和差异再提交合并审查。
- PR 描述说明改动目的、行为影响、验证命令与结果，以及尚未覆盖的场景。涉及权限、隐私、协议或版本时，注明影响与迁移要求。

## 提交规范与检查

提交标题遵守 Conventional Commits，格式为 `type(scope)!: description`，其中 scope 和 `!` 可省略。例如 `fix(web): preserve drafts when switching sessions`。

允许的类型为 `feat`、`fix`、`docs`、`style`、`refactor`、`perf`、`test`、`build`、`ci`、`chore` 和 `revert`。Git 合并提交免检。执行 `git revert` 时，将默认标题改为 `revert: <description>`。

在每个工作树安装依赖时，Husky 注册 `pre-commit` 和 `commit-msg`。前者防止直接向 `main` 提交，检查任务分支名、暂存区空白、已跟踪文件的未暂存改动，并执行 `pnpm check`。后者检查提交标题。CI 对同仓库的非 Bot PR 检查分支名。来自 fork 或由 Bot 创建的 PR 跳过分支名检查。所有 PR 仍会校验新增的非合并提交。提交前执行 `pnpm check`，阶段交付前执行 `pnpm verify`。

## 文档与版本

文档提供简体中文与英文两份，同目录保留原文件名和对应的 `*.en.md`，开头提供双向语言切换。更新行为、契约、命令或检查要求时，同步维护两种语言。功能说明标明当前实现和草案的边界。

搭建环境、运行和测试参见[开发指南](docs/development.md)。版本调整、发布演练和实际发布参见[版本与发布](docs/releases.md)。
