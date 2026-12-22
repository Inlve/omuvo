import assert from 'node:assert/strict';
import test from 'node:test';
import { nextVersion, releaseNotes } from './version.ts';

test('stable versions and prereleases advance monotonically', () => {
  assert.equal(nextVersion('0.1.0', 'patch'), '0.1.1');
  assert.equal(nextVersion('0.1.0', 'minor'), '0.2.0');
  assert.equal(nextVersion('0.1.0', 'major'), '1.0.0');
  assert.equal(nextVersion('0.1.0', '0.2.0-rc.1'), '0.2.0-rc.1');
  assert.equal(nextVersion('0.2.0-rc.1', '0.2.0'), '0.2.0');
  for (const bad of ['0.1.0', '0.0.1', 'v0.2.0', '01.1.0', '1.2', '0.2.0+meta']) {
    assert.throws(() => nextVersion('0.1.0', bad));
  }
});

test('a tag requires one matching nonempty release section', () => {
  const log = '# Notes\n\n## 0.2.0\n\nNew\n\n## 0.1.0\n\nOld';
  assert.equal(releaseNotes(log, '0.2.0', 'v0.2.0'), 'New');
  assert.throws(() => releaseNotes(log, '0.2.0', 'v0.1.0'));
  for (const bad of ['', log + '\n' + log, '## 0.2.0\n\n']) {
    assert.throws(() => releaseNotes(bad, '0.2.0', 'v0.2.0'));
  }
});
