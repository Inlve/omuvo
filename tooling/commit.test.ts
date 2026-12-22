import assert from 'node:assert/strict';
import test from 'node:test';
import { hasConventionalBranch, hasConventionalHeader } from './commit.ts';

test('accepts scopes, breaking changes, localized subjects and message bodies', () => {
  for (const message of [
    'feat: add a workspace',
    'fix(@omuvo/runtime)!: 修正连接恢复状态',
    'feat!: replace a configuration key',
    'docs(protocol/v1): describe reconnect behavior\r\n\r\nKeep the workspace alive.',
    'revert: restore the previous default\n\nRefs: 1234567',
  ]) {
    assert.equal(hasConventionalHeader(message), true, message);
  }
});

test('rejects free-form subjects, invalid scopes and missing descriptions', () => {
  for (const message of [
    '',
    'update the workspace',
    'feat:    ',
    'fix:  wrong spacing',
    '  feat: invalid indentation',
    'fix:missing space',
    'fix(): empty scope',
    'fix(work space): invalid scope',
    'feature: add a workspace',
    'unknown: add a feature',
    'Merge branch example',
    'Revert "feat: add a workspace"',
  ]) {
    assert.equal(hasConventionalHeader(message), false, message);
  }
});

test('accepts feature and maintenance branches with lowercase kebab case', () => {
  for (const ref of [
    'docs/community-guidelines',
    'feature/v2-session-list',
    'ci/fast-checks',
    'fix/pagination',
    'revert/build-cache',
  ]) {
    assert.equal(hasConventionalBranch(ref), true, ref);
  }
});

test('rejects branch names outside the task convention', () => {
  for (const ref of [
    '',
    'main',
    'develop',
    'feat/v2-session-list',
    'codex/community-guidelines',
    'unknown/scope',
    'docs/',
    'docs/Community-guidelines',
    'docs/community_guidelines',
    'docs/community//guidelines',
    'docs/community--guidelines',
    'docs/-community',
    'docs/community-',
    'docs/community\n',
    'refs/heads/docs/community-guidelines',
  ]) {
    assert.equal(hasConventionalBranch(ref), false, ref);
  }
});
