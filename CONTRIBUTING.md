# Contributing

See [support](SUPPORT.md) for general questions and the [security policy](SECURITY.md) for reporting suspected vulnerabilities. Follow the [code of conduct](CODE_OF_CONDUCT.md) when collaborating.

## Branches and stage delivery

- Start each stage in a task branch and a separate Git worktree, using the latest `main` by default. The protected `main` is the synchronization baseline. Changes land through PRs.
- Use `feature/<kebab-case>` for feature branches and the corresponding commit type as the prefix for other work, such as `docs/community-guidelines` or `fix/session-reconnect`. Use lowercase ASCII letters and digits separated by hyphens. Use `feat:` for Conventional Commit subjects that introduce a feature.
- Open one PR per stage. The PR may contain one or more commits. After local verification, sign the commits, push normally, and open the PR. Push review fixes to the same branch.
- Open PRs directly against `main` as the integration branch. A stage that depends on an earlier unmerged stage can temporarily target its dependency branch. Once the dependency lands, check the PR target and diff before submitting it for merge review.
- Describe the purpose, behavior changes, verification commands and results, and any remaining gaps in the PR. Call out impacts and migration requirements for permissions, privacy, protocols, or versions.

## Commit format and checks

Use the Conventional Commits subject format `type(scope)!: description`. The scope and `!` are optional. For example, `fix(web): preserve drafts when switching sessions`.

Allowed types are `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, and `revert`. Git merge commits are exempt. For `git revert`, change the generated subject to `revert: <description>`.

Installing dependencies in each worktree registers the Husky `pre-commit` and `commit-msg` hooks. The former blocks direct commits to `main`, checks task branch names, staged whitespace, and unstaged changes to tracked files, and runs path-scoped checks (full `pnpm check` when root configuration, manifests, lockfiles, tooling, scripts, workflows, or hooks change; otherwise Prettier plus TypeScript checks for `apps/`/`packages/` or Rust checks for `crates/`, with TS files under `crates/` also triggering TypeScript checks). The latter validates commit subjects. CI checks branch names on same-repository PRs opened by non-bot accounts. PRs from forks or opened by bots skip the branch name check. Every PR still checks all new non-merge commits.

During rapid development, PRs and pushes to `main` run `pnpm check:full` and `pnpm test:unit` on Ubuntu. Run `pnpm check` or `pnpm check:full` locally before delivery, and use `pnpm verify` for full local verification including native CLI integration tests. The [manual release workflow](docs/releases.md) retains the three-platform matrix.

## Documentation and versions

Maintain Simplified Chinese and English versions of the product README, module, extension, and plugin documentation, and contracts and their acceptance documents. Keep each `*.md` and `*.en.md` pair in the same directory with language links near the top. Update both versions when behavior, contracts, commands, or requirements change. Keep development and release guides, the changelog, community documents, and templates in one English version. State which capabilities are implemented and which are drafts.

See the [development guide](docs/development.md) for setup, running the app, and testing. See [versioning and releases](docs/releases.md) for version changes, dry runs, and publishing.
