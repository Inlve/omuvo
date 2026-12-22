#!/bin/sh
set -eu

if [ "$(git rev-parse --is-inside-work-tree 2>/dev/null || true)" != true ]; then
  printf '%s\n' 'Run this check inside a Git worktree.' >&2
  exit 1
fi

if [ -n "$(git rev-parse --show-prefix)" ]; then
  printf '%s\n' 'Run this check from the worktree root.' >&2
  exit 1
fi

if git ls-files --error-unmatch -- .codex/config.toml >/dev/null 2>&1; then
  printf '%s\n' 'Private Codex configuration is tracked. Resolve this before continuing.' >&2
  exit 1
fi

if ! git check-ignore --quiet -- .codex/config.toml; then
  printf '%s\n' 'Private Codex configuration must be ignored by Git.' >&2
  exit 1
fi

git status --short --branch
