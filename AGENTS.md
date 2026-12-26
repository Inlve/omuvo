# omuvo engineering collaboration

## Frontend design

- Read [DESIGN.md](DESIGN.md) before frontend work. It is the v2.3 baseline for the six 1440×900 reference screens in [Stitch](https://stitch.google.com/projects/2955460446829779310). Keep narrow layouts accessible.
- Use semantic utilities backed by `@omuvo/ui/tokens.css`, with local Inter and JetBrains Mono. Resolve the device preference (`dark`, `light`, `system`) to `html[data-theme]`; default to dark.
- Run `pnpm ui:check` (part of `pnpm check`). Keep dark/light keys symmetric. Do not add literal colors, palette utilities, remote fonts, or native selects. Retire the legacy CSS and select baselines as controls migrate; never expand them.

## Worktrees

- Before starting, use `git rev-parse --show-toplevel` and `git status --short --branch` to verify the Git root, branch or detached HEAD state, and task scope. Inspect existing changes and preserve other work.
- Make changes only in the assigned worktree. Each phase uses one worktree, one task branch, and one PR. Split the work into logical commits as needed and push follow-up fixes to the same PR branch.
- Name feature branches `feature/<kebab-case>`. Use the corresponding [commit type](CONTRIBUTING.md#commit-format-and-checks) as the branch prefix for other work, as in `docs/community-guidelines`. Use lowercase ASCII letters and digits separated by hyphens.
- PRs target the integration branch `main` directly. A phase that depends on unmerged work may temporarily target its dependency branch. Verify the PR base and diff after the dependency merges and before continuing review.
- Keep private configuration and credentials on their original host. Never copy them to another worktree or add them to version control. Use placeholders in examples.
- When changing dependencies, build artifacts, caches, environment variables, or developer commands, review and update `.gitignore`, the Codex environment configuration, setup scripts, and related docs as needed. Validate affected workflows in a clean worktree to ensure that private files are ignored and required files can be checked out.
- Keep `main` as the integration baseline. Code and documentation changes use separate task branches and worktrees and land through PRs.
- In a new worktree, run `sh scripts/check-worktree.sh` and `pnpm install --frozen-lockfile`. Run `pnpm check` before committing and handing off development changes. Use `pnpm verify` for full local verification. Follow the [release workflow](docs/releases.md) for version changes. Tagging and publishing require authorization.

## Phase delivery

- Report local checks and results before delivery. Sign commits, push normally, and open a PR within the authorized scope. Proceed with actions already authorized and confirm other actions first.
- For authorized merges, wait for the development checks on the latest PR head, review the diff, and resolve actionable review comments. Review failures remain pending. Recheck the head SHA before merging and confirm the PR is closed as merged afterward. Publishing requires separate authorization.
- Use Conventional Commits, for example `feat(ui): add message catalogs` or `fix(runtime)!: require a single conversation owner`. Local hooks and CI validate commit messages and quality checks.

## Responsibility and acceptance

- For complex tasks, the lead agent defines scope, dependencies, and acceptance criteria before delegating. Execution agents implement and validate within scope. Independent tasks may run in parallel, and simple tasks can be handled directly.
- If the same validation step fails twice in a row, the real interface or code structure diverges substantially from the plan, or an unaddressed architecture decision or change to an agreed design is required, the execution agent pauses the affected work and returns the decision to the lead agent.
- When changing a module, extension, or plugin, review related documentation, interface contracts, behavior specifications, and tests. Report the checks run, their results, and coverage gaps at delivery. The lead agent verifies against the acceptance criteria.
- An Agent that implements existing semantics must fit through an adapter, its registration and capability declaration, and shared contract tests. Shared lifecycle code and frontend actions must consume those contracts without Agent-specific branches. Evolve the contract separately for genuinely new semantics. See the [Agent lifecycle acceptance cases](docs/capabilities.en.md#agent-lifecycle-acceptance).
- Independently model the logical session, native binding generation, process, client connection, subscription, turn, interaction, and operation receipt. Acceptance must cover completion racing interruption, stale events, reconnect with an uncertain write, and denied or unsupported operations. Block conflicting writes while outcomes remain unknown, and preserve authority across all recovery paths.
- Reuse a healthy bidirectional native process across turns when the protocol and authorization scope permit it. Start session resources on demand. Reclaim idle sessions by least recent effective use. Viewing history or reloading a client must not acquire or extend a write lease. Never evict an active turn or its running background work to satisfy an idle limit.
- Run the shared adapter conformance suite for each new adapter. Prove warm reuse and cold native recovery separately. Check process identity across consecutive turns, session identity after release, and isolation of late events. Document and review any per-turn process exception, its protocol or safety constraint, and its alternative test in the adapter docs.
- Maintain Simplified Chinese and English versions of the product README, module, extension, and plugin documentation, and contracts and their acceptance documents. Keep the `*.md` and `*.en.md` counterparts in the same directory with links between them. Keep development and release guides, the changelog, community documents, and templates in one English version.

## Capability boundaries

- Keep platform APIs and native Agent protocols in adapters. Shared components consume typed operations and subscribe to changes. Keep platform detection in the composition layer and use Agent names only for presentation or adapter selection.
- Give equivalent implementations the same operation. Register optional actions at the feature that uses them. A new provider should not require OS checks throughout the UI. A new operation may need a label, presentation and typed handler. Avoid a catch-all IPC or command interface.
- Separate client capabilities, negotiated Runtime methods, Agent Profile support, session state and Worker authority. An existing session stays with its original Profile. A display label, available button or protocol handshake grants no permission.
- Discover capabilities without prompting or performing the operation. Refresh on relevant changes. Recheck authorization, target and limits at execution. Fail closed for unknown or stale authority. Allow fallback only when it preserves intent, scope, privacy and side effects.
- Keep plugins behind the same scoped interfaces. Never expose arbitrary file paths, raw IPC, credentials or native handles as generic plugin capabilities.
- Test the same feature with a basic provider, an enhanced provider and a missing or withdrawn capability. Cover denial and cancellation without prompting the developer, and verify an unavailable action cannot silently change the target, Agent or destination. See [capability design](docs/capabilities.en.md).

## Review guidelines

These guidelines apply to GitHub code review agents and human reviewers.

- Review changes actually introduced by the PR against its target branch. Trace affected normal entry points, protocol boundaries, and call paths. Report only issues supported by evidence from the diff and existing behavior. Skip unrelated existing problems, unverified speculation, and style covered by formatting tools.
- Sort findings by severity. P0 findings must block merging immediately, such as broad unauthorized access or irreversible data loss. P1 findings cause material security, correctness, or availability regressions under identifiable conditions. Report lower-priority findings only when they have a concrete consequence worth fixing. State when there are no substantiated findings.
- For each finding, give its priority, the most relevant changed file and line, the impact, the triggering conditions or reproduction steps, and an actionable fix. Cite test results or code evidence. For missing tests, identify the specific case and expected assertion. Distinguish checks actually run, conclusions drawn from static review, and unverified scenarios.
- Review product data egress, local log redaction, the default network binding, and resource attribution and enforcement for Agents, subprocesses, and omuvo itself. Check concurrent writes to the same session, reconnect behavior, native write locks, and retries of unconfirmed side effects.
- Verify independent Runtime and Worker authorization and resource checks. Client claims must never widen permissions. Check protocol fields, error codes, event ordering, and recovery semantics against the contracts, and verify compatibility with existing data and older clients.
- For Agent lifecycle changes, trace ownership from each command to the current binding generation and operation receipt. Check completion and stop ordering, rejection of late events, and recovery from an interrupted connection or process. Check that unknown results block conflicting writes and denied operations cannot fall back to broader authority. Require evidence that equivalent Agent behavior uses the shared contract across adapters, with shared lifecycle and UI paths free of brand-specific policy.
- Review dependency provenance, lockfiles, CI permissions, and release entry points. Check that changes to behavior, contracts, commands, or verification requirements update the affected documentation. For documents maintained in both languages, check both versions.
- For identity, networking, credentials, sandboxing, resources, and releases, use the [security review checklist](SECURITY.md#security-review-checklist). Keep credentials, session contents, and other sensitive data out of review comments. Follow the security reporting process to share potential vulnerability details privately.
