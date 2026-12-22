# omuvo 工程协作

## Worktree

- 开工前用 `git rev-parse --show-toplevel` 和 `git status --short --branch` 核对 Git 根目录、当前分支或 detached HEAD 状态与任务范围。检查已有改动，避免覆盖其他工作。
- 仅在分配的 worktree 内修改。每个阶段使用一个 worktree、一个任务分支和一个面向 `main` 的 PR。阶段内可以按逻辑分成多个提交，后续修复继续推送到该 PR 的分支。
- 私有配置和凭据留在本机。禁止复制到其他 worktree 或纳入版本控制，示例使用占位值。
- 引入或调整依赖、构建产物、缓存、环境变量或开发命令时，同步检查并按需更新 `.gitignore`、Codex 环境配置、初始化脚本和相关文档。在干净的 worktree 中验证受影响的流程，确认私有文件被忽略、必要文件可检出。

- `main` 只作同步基线，开发和文档使用独立任务分支与 worktree，通过 PR 合入。
- 新工作树执行 `sh scripts/check-worktree.sh` 和 `pnpm install --frozen-lockfile`。提交前执行 `pnpm check`，交付前执行 `pnpm verify`。涉及版本变更时按 [发布流程](docs/releases.md) 检查，未经授权不得打标签或发布。

## 阶段交付

- 阶段验证完成后，先汇报本地检查和结果，再按已授权范围签名提交、普通推送并创建 PR。已有授权时直接完成相应步骤，其余操作先确认。合并与发布各自按相应授权执行。
- 提交消息使用 Conventional Commits，例如 `feat(ui): add message catalogs` 或 `fix(runtime)!: require a single conversation owner`。提交消息与质量检查由本地钩子和 CI 校验。

## 分工与验收

- 复杂任务由主代理先明确范围、依赖和验收标准，再委派执行。执行代理负责范围内的实现与验证。互不冲突的任务可以并行，简单任务可直接处理。
- 同一验证步骤连续失败两次、实际接口或代码结构明显偏离计划、出现未覆盖的架构决策或需要改变既定方案时，执行代理暂停相关改动，向主代理报告并交还决策。
- 模块、扩展或插件发生变更时，同步检查相关文档、接口契约、行为规范和验证。交付时说明执行过的检查、结果和未覆盖项，由主代理依据验收标准复核。
