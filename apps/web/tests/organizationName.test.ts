import assert from 'node:assert/strict';
import test from 'node:test';
import { decodeControlMessage } from '@omuvo/protocol/v1';
import { organizationNameIssue, trimOrganizationName } from '../src/organizationName.ts';

const encoder = new TextEncoder();

function decodeName(name: string, scope: 'workspace' | 'project') {
  const workspace = {
    id: 'workspace',
    name: scope === 'workspace' ? name : 'Workspace',
    projects: scope === 'project' ? [{ id: 'project', name }] : [],
  };
  return decodeControlMessage(
    encoder.encode(
      JSON.stringify({
        kind: 'request',
        requestId: 'request',
        method: 'Workbench.save',
        params: {
          expectedRevision: '0',
          state: {
            workspaces: [workspace],
            assignments: [],
            positions: [],
            layout: {
              sidebarWidth: 270,
              readingWidth: 800,
              sidebarPosition: 'left',
              showReviews: false,
              showLibrary: false,
              showQuota: true,
              order: 'recent',
              showUnassigned: true,
              showDates: true,
              sendShortcut: 'enter',
            },
          },
        },
      }),
    ),
  );
}

test('organization names match workbench wire byte and Unicode boundaries', () => {
  const valid = ['a'.repeat(128), '研'.repeat(42) + 'ab', '🚀'.repeat(32), '  团队  '];
  const invalid = [
    ['a'.repeat(129), 'length'],
    ['研'.repeat(43), 'length'],
    ['🚀'.repeat(33), 'length'],
    ['\u3000 ', 'empty'],
    ['Team\u0085', 'control'],
    ['Team\u0009', 'control'],
    ['Team\u000a', 'control'],
  ] as const;

  for (const name of valid) {
    assert.equal(organizationNameIssue(name), undefined);
    assert.doesNotThrow(() => decodeName(name, 'workspace'));
    assert.doesNotThrow(() => decodeName(name, 'project'));
  }

  for (const [name, issue] of invalid) {
    assert.equal(organizationNameIssue(name), issue);
    assert.throws(() => decodeName(name, 'workspace'));
    assert.throws(() => decodeName(name, 'project'));
  }

  assert.equal(trimOrganizationName('  团队  '), '团队');
});
