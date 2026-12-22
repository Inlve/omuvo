import assert from 'node:assert/strict';
import test from 'node:test';
import { bilingualReleaseNotes, nextVersion, promoteChangelog, releaseNotes } from './version.ts';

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

test('a release promotes a single populated Unreleased section in each language', () => {
  const chinese = promoteChangelog(
    '# omuvo\n\n## Unreleased\n\n- 更新说明\n',
    '0.2.0',
    'CHANGELOG.md',
  );
  const english = promoteChangelog(
    '# omuvo\n\n## Unreleased\n\n- Release notes\n',
    '0.2.0',
    'CHANGELOG.en.md',
  );
  assert.match(chinese, /## Unreleased\n\n## 0\.2\.0\n\n- 更新说明/u);
  assert.match(english, /## Unreleased\n\n## 0\.2\.0\n\n- Release notes/u);
  assert.equal(
    bilingualReleaseNotes(chinese, english, '0.2.0', 'v0.2.0'),
    '## 简体中文\n\n- 更新说明\n\n## English\n\n- Release notes',
  );
});

test('a missing, empty, or duplicate section in either language fails validation', () => {
  const published = '## 0.2.0\n\n- Release notes';
  for (const log of ['', '## 0.2.0\n\n', `${published}\n\n${published}`]) {
    assert.throws(() => bilingualReleaseNotes(log, published, '0.2.0', 'v0.2.0'), /CHANGELOG\.md/u);
    assert.throws(
      () => bilingualReleaseNotes(published, log, '0.2.0', 'v0.2.0'),
      /CHANGELOG\.en\.md/u,
    );
  }
  for (const log of [
    '',
    '## Unreleased\n\n',
    '## Unreleased\n\nA\n\n## Unreleased\n\nB',
    `## Unreleased\n\nNew\n\n${published}`,
  ]) {
    assert.throws(() => promoteChangelog(log, '0.2.0', 'CHANGELOG.en.md'), /CHANGELOG\.en\.md/u);
  }
});
