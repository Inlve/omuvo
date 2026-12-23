import assert from 'node:assert/strict';
import test from 'node:test';
import type { AgentInspectResult } from '@omuvo/protocol/v1';
import { resolveModelSelection } from '../src/modelSelection.ts';

const profile = { profileId: 'profile-a', agentKind: 'codex' } as const;
const selection = { ...profile, model: 'fixture-text', effort: 'high' };
const catalog: AgentInspectResult = {
  profileId: profile.profileId,
  policy: 'read_only',
  tools: true,
  mcp: false,
  skills: false,
  commands: [],
  models: [
    { model: 'fixture-text', label: 'Text Model', efforts: ['low', 'high'], image: false },
    { model: 'fixture-image', label: 'Image Model', efforts: [], image: true },
  ],
  modelStatus: 'available',
};

test('an explicit override needs the same Profile and a current model and effort', () => {
  assert.deepEqual(resolveModelSelection(selection, profile, catalog, false), {
    model: 'fixture-text',
    effort: 'high',
  });
  assert.equal(resolveModelSelection(selection, profile, undefined, false), undefined);
  assert.equal(
    resolveModelSelection(selection, { ...profile, agentKind: 'pi' }, catalog, false),
    undefined,
  );
  assert.equal(
    resolveModelSelection(selection, profile, { ...catalog, profileId: 'profile-b' }, false),
    undefined,
  );
  assert.equal(
    resolveModelSelection({ ...selection, effort: 'max' }, profile, catalog, false),
    undefined,
  );
  assert.equal(
    resolveModelSelection(selection, profile, { ...catalog, modelStatus: 'unavailable' }, false),
    undefined,
  );
});

test('a selected model needs image modality to send an attachment', () => {
  assert.equal(resolveModelSelection(selection, profile, catalog, true), undefined);
  assert.deepEqual(
    resolveModelSelection(
      { ...profile, model: 'fixture-image' },
      profile,
      { ...catalog, modelStatus: 'partial' },
      true,
    ),
    { model: 'fixture-image' },
  );
});
