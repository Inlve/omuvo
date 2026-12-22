# Versioning and releases

The product uses a single SemVer version. The root `package.json` version is the product version. All private workspace packages and Cargo's `workspace.package.version` stay in sync with it. The `crates/protocol` crate negotiates the protocol version independently. A product version bump leaves the protocol version unchanged. Version 0.1.0 is the current engineering baseline.

## Prepare a version

1. Create a task worktree from the latest `main`. Record user-visible changes in the Unreleased section of [CHANGELOG.md](../CHANGELOG.md).
2. Run `pnpm version:bump patch`, or pass `minor`, `major`, or an explicit version such as `0.2.0-rc.1`. The new version must be greater than the current one. The tool synchronizes package manifests, `Cargo.lock`, and `CHANGELOG.md`. Commit and tag creation are manual.
3. Review the full diff. Run `pnpm install --frozen-lockfile`, `pnpm verify`, and `pnpm release:check v0.1.1`, substituting the actual tag. The release check validates and prints the notes for that version. Regenerate affected lockfiles first if dependencies changed.
4. Deliver version preparation as one stage following the [contributing guide](../CONTRIBUTING.md). After verification, sign the commits, push the branch, and open one PR. Push review fixes to the same branch. PRs and pushes to `main` run static checks on Ubuntu. Use the manual workflow for the three-platform release checks, builds, and publication.

## Dry run and publish

In GitHub Actions, select `main` in **Quality and release** and enter a v-prefixed tag matching the product version. Leave `publish` disabled for a dry run that saves only the build artifacts. After checking the artifacts, an authorized maintainer can run the workflow again with `publish` enabled. Publishing creates a GitHub Release only when all three verification jobs pass, `main` still points to the verified revision, and the tag is unused. A version with a prerelease suffix creates a prerelease. If publishing fails, check for existing tags and draft releases before retrying. Do not overwrite an existing release.

The release includes GitHub source archives, a Web static asset archive, and `SHA256SUMS`. The Web assets require a matching Runtime. Desktop installer signing, automatic updates, and publishing npm packages or crates are outside this stage. Verification uses read-only repository permissions. The publish job receives write access separately.

Linux and macOS run a real Codex process against an isolated model fixture on the loopback interface. Windows runs builds, static analysis, and tooling, language, and Rust tests. Windows native process integration is validated separately.
