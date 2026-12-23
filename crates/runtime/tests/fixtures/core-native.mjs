#!/usr/bin/env node
import assert from 'node:assert/strict';
import { appendFileSync, existsSync } from 'node:fs';
import { createInterface } from 'node:readline';

const workspace = __OMUVO_WORKSPACE__;
const journal = __OMUVO_TEST_JOURNAL__;
const thread = {
  id: 'native-existing',
  cwd: workspace,
  preview: 'Existing history',
  turns: __OMUVO_HISTORY__,
};
const turn = { id: 'native-turn', status: 'inProgress' };
let active = false;

const emit = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const notify = (method, params) => emit({ method, params });
const input = createInterface({ input: process.stdin });
input.on('line', (line) => {
  const request = JSON.parse(line);
  if (request.method) appendFileSync(journal, `${request.method}\n`);
  if (request.id === 9001 && request.result) {
    appendFileSync(journal, 'native/approval\n');
    notify('serverRequest/resolved', { threadId: thread.id, requestId: 9001 });
    return;
  }
  const reply = (result) => emit({ id: request.id, result });
  switch (request.method) {
    case 'initialize':
      reply(
        existsSync(workspace + '/model-catalog')
          ? { userAgent: 'omuvo/0.172.0 fixture' }
          : process.env.OMUVO_TEST_IMAGE_AGENT
            ? { userAgent: process.env.OMUVO_TEST_IMAGE_AGENT }
            : {},
      );
      break;
    case 'model/list':
      assert.deepEqual(request.params, { limit: 32, includeHidden: false });
      reply({
        data: [
          {
            model: 'fixture-model',
            hidden: false,
            displayName: 'Fixture model',
            supportedReasoningEfforts: (existsSync(workspace + '/stale-catalog')
              ? ['low', 'ultra']
              : ['low', 'high', 'ultra']
            ).map((reasoningEffort) => ({ reasoningEffort })),
            inputModalities: ['text'],
          },
          { model: 'hidden-model', hidden: true },
        ],
        nextCursor: null,
      });
      break;
    case 'thread/list':
      reply({ data: [thread], nextCursor: null });
      break;
    case 'thread/read':
    case 'thread/resume':
      reply({ thread });
      break;
    case 'turn/start':
      if (active) throw new Error('duplicate native start');
      active = true;
      if (existsSync(workspace + '/model-catalog')) {
        assert.equal(request.params.model, 'fixture-model');
        assert.equal(request.params.effort, 'high');
        notify('turn/started', { threadId: thread.id, turn });
        reply({ turn });
        active = false;
        notify('turn/completed', { threadId: thread.id, turn: { ...turn, status: 'completed' } });
        break;
      }
      if (process.env.OMUVO_TEST_IMAGE_FIXTURE) {
        assert.deepEqual(request.params.input, [
          { type: 'text', text: 'describe fixture', text_elements: [] },
          { type: 'image', url: 'data:image/png;base64,' + process.env.OMUVO_TEST_IMAGE_FIXTURE },
        ]);
        notify('turn/started', { threadId: thread.id, turn });
        notify('item/completed', {
          threadId: thread.id,
          turnId: turn.id,
          item: {
            id: 'fixture-image',
            type: 'userMessage',
            content: request.params.input,
          },
        });
        reply({ turn });
        active = false;
        notify('turn/completed', { threadId: thread.id, turn: { ...turn, status: 'completed' } });
        break;
      }
      if (request.params.input[0].text === 'late') {
        emit({ id: request.id, error: { message: 'fixture omits dispatch evidence' } });
        setTimeout(() => {
          notify('turn/started', { threadId: thread.id, turn });
          active = false;
          notify('turn/completed', { threadId: thread.id, turn: { ...turn, status: 'completed' } });
        }, 200);
        break;
      }
      notify('turn/started', { threadId: thread.id, turn });
      notify('item/started', {
        threadId: thread.id,
        turnId: turn.id,
        item: { id: 'native-item', type: 'agentMessage', text: '' },
      });
      notify('item/agentMessage/delta', {
        threadId: thread.id,
        turnId: turn.id,
        itemId: 'native-item',
        delta: 'hello',
      });
      reply({ turn });
      if (request.params.input[0].text === 'approval') {
        emit({
          id: 9001,
          method: 'item/commandExecution/requestApproval',
          params: {
            threadId: thread.id,
            turnId: turn.id,
            itemId: 'native-command',
            command: 'printf fixture',
            availableDecisions: ['accept', 'decline'],
          },
        });
      }
      break;
    case 'turn/interrupt':
      if (!active || request.params.turnId !== turn.id) throw new Error('incorrect native stop');
      active = false;
      turn.status = 'interrupted';
      reply({});
      notify('turn/completed', { threadId: thread.id, turn });
      break;
    case 'thread/unsubscribe':
      reply({ status: 'unsubscribed' });
      notify('thread/closed', { threadId: thread.id });
      break;
    default:
      if (request.id !== undefined)
        emit({ id: request.id, error: { code: -32601, message: 'unsupported fixture method' } });
  }
});
