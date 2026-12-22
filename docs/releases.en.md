# Versioning and releases

[简体中文](releases.md) · English

The product uses a single SemVer version. The root `package.json` version is the product version. All private workspace packages and Cargo's `workspace.package.version` stay in sync with it. The `crates/protocol` crate negotiates the protocol version independently. A product version bump leaves the protocol version unchanged. Version 0.1.0 is the current engineering baseline.

## Prepare a version

1. Start a task worktree from the latest `main`. Record user-visible changes under Unreleased in [CHANGELOG.md](../CHANGELOG.md) and [CHANGELOG.en.md](../CHANGELOG.en.md).
2. Run `pnpm version:bump patch`. You can also use `minor`, `major`, or an explicit version such as `0.2.0-rc.1`. The new version must be greater than the current version. The command syncs package manifests, `Cargo.lock`, and both changelogs without committing or tagging.
3. Review the full diff. Run `pnpm install --frozen-lockfile`, `pnpm verify`, and `pnpm release:check v0.1.1` using the actual version. The release check prints notes in both languages. Regenerate any affected lockfiles first if dependencies changed.
4. Deliver version preparation as one stage following the [contributing guide](../CONTRIBUTING.en.md). After verification, sign the commits, push the branch, and open one PR. Push review fixes to the same branch. The release-preparation PR and pushes to `main` run checks and builds. Publishing uses the workflow below.

## Dry run and publish

In GitHub Actions, select `main` in **Quality and release** and enter a v-prefixed tag matching the product version. Leave `publish` disabled for a dry run that saves only the build artifacts. After checking the artifacts, an authorized maintainer can run the workflow again with `publish` enabled. Publishing creates a GitHub Release only when all three verification jobs pass, `main` still points to the verified revision, and the tag is unused. A version with a prerelease suffix creates a prerelease. If publishing fails, check for existing tags and draft releases before retrying. Do not overwrite an existing release.

The release includes GitHub source archives, a Web static asset archive, and `SHA256SUMS`. The Web assets require a matching Runtime. Desktop installer signing, automatic updates, and publishing npm packages or crates are outside this stage. Verification uses read-only repository permissions. The publish job receives write access separately.

Linux and macOS run a real Codex process against an isolated model fixture on the loopback interface. Windows runs builds, static analysis, and tooling, language, and Rust tests. Windows native process integration is validated separately.
