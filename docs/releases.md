# 版本与发布

简体中文 · [English](releases.en.md)

产品采用统一的 SemVer。根 `package.json` 的 `version` 是产品版本，所有私有工作区包和 Cargo 的 `workspace.package.version` 与它同步。协议版本由 `crates/protocol` 独立协商，产品升版不会自动调整协议号。当前工程基线为 0.1.0。

## 准备版本

1. 从最新 `main` 创建任务工作树，在 [CHANGELOG.md](../CHANGELOG.md) 和 [CHANGELOG.en.md](../CHANGELOG.en.md) 的 Unreleased 下记录用户可见的变化。
2. 运行 `pnpm version:bump patch`，也可用 `minor`、`major` 或显式版本（如 `0.2.0-rc.1`）。新版本必须大于当前版本。工具同步包清单、`Cargo.lock` 和两份变更记录，不提交也不创建标签。
3. 检查完整差异，运行 `pnpm install --frozen-lockfile`、`pnpm verify` 和 `pnpm release:check v0.1.1`（按实际版本替换）。发布检查同时输出中英文版本说明。若更新了依赖，先重新生成相应锁文件。
4. 依据[贡献指南](../CONTRIBUTING.md)将版本准备工作作为一个阶段交付。验证后签名提交、推送任务分支并创建一个 PR，审核修复继续推送到同一分支。版本准备 PR 和 `main` 推送会触发检查与构建，发布使用下述流程。

## 演练与发布

从 GitHub Actions 的 **Quality and release** 选择 `main`，输入与产品版本一致的 v 标签。关闭 `publish` 进行演练，仅保存构建产物。核验后由有权限的维护者显式开启 `publish` 再运行。发布任务在三平台验证均通过、`main` 仍指向受验提交且标签未被占用时创建 GitHub Release。带预发布后缀的版本发布为预发布版。失败时先检查已有标签及草稿，再决定是否重试。禁止覆盖已发布版本。

当前交付包含 GitHub 源码、Web 静态资源压缩包与 `SHA256SUMS`。Web 资源需要配套 Runtime。桌面安装包签名、自动更新、对外发布 npm 包和 crate 不在本阶段范围内。验证任务只读仓库，发布任务独立获得写权限。

Linux 和 macOS 在回环地址运行真实 Codex 进程和隔离模型夹具。Windows 运行构建、静态检查、工程工具、语言与 Rust 测试，原生进程接入另行验收。
