#!/usr/bin/env node
import { appendFileSync, existsSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { setTimeout } from 'node:timers/promises';

const workspace = __OMUVO_WORKSPACE__;
const journal = __OMUVO_TEST_JOURNAL__;
const readingHistory = __OMUVO_READING_HISTORY__;
const composer = __OMUVO_TEST_COMPOSER__;
const history = readingHistory
  ? Array.from({ length: 25 }, (_, index) => ({
      id: `reading-turn-${index}`,
      status: 'completed',
      items: [
        {
          id: `reading-user-${index}`,
          type: 'userMessage',
          content: [{ type: 'text', text: `Reading query ${index}` }],
        },
        {
          id: `reading-agent-${index}`,
          type: 'agentMessage',
          text:
            index === 0
              ? 'Unique archived answer\n\nMath $x^2$\n\n$$\n\\sum_{i=1}^{n} i\n$$\n\n![](https://fixture.invalid/img)\n\n' +
                'Reading archive paragraph. '.repeat(139) +
                '\n\nArchived answer tail'
              : `Reading reply ${index}`,
        },
      ],
    }))
  : [];
const threads = [
  {
    id: 'native-existing',
    cwd: workspace,
    preview: 'Existing history',
    turns: history,
    model: composer ? 'fixture-configured' : undefined,
  },
  { id: 'native-other', cwd: workspace, preview: 'Other history', turns: [] },
];
let turnCount = 0;
let active;
let pendingApproval;
let pendingQuestion;
let rejectedFirstMemoryTurn = false;
let deferredStop;

const emit = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const notify = (method, params) => emit({ method, params });
const record = (action) => appendFileSync(journal, `${action}\n`);
const input = createInterface({ input: process.stdin });

async function waitForGate(gate, turn) {
  const deadline = Date.now() + 10_000;
  while (active?.turn === turn && !existsSync(`${journal}.${gate}`)) {
    if (Date.now() >= deadline) throw new Error(`fixture gate was never opened: ${gate}`);
    await setTimeout(10);
  }
  return active?.turn === turn;
}

async function requestApproval(threadId, turn, gated) {
  if (gated && !(await waitForGate('activity-approval', turn))) return;
  const id = 9000 + turnCount;
  pendingApproval = { id, threadId };
  emit({
    id,
    method: 'item/commandExecution/requestApproval',
    params: {
      threadId,
      turnId: turn.id,
      itemId: `native-command-${turnCount}`,
      command: 'printf fixture',
      availableDecisions: ['accept', 'decline'],
    },
  });
}

async function continueEarlierItem(threadId, turn, itemId) {
  const tailId = `${itemId}-tail`;
  notify('item/started', {
    threadId,
    turnId: turn.id,
    item: { id: tailId, type: 'agentMessage', text: '' },
  });
  notify('item/agentMessage/delta', {
    threadId,
    turnId: turn.id,
    itemId: tailId,
    delta: 'Later reading position item',
  });
  for (const gate of ['paused-earlier-output', 'following-earlier-output']) {
    if (!(await waitForGate(gate, turn))) return;
    notify('item/agentMessage/delta', {
      threadId,
      turnId: turn.id,
      itemId,
      delta:
        '\n\n' +
        Array.from({ length: 12 }, (_, index) => `${gate} paragraph ${index + 1}`).join('\n\n'),
    });
  }
}

input.on('line', (line) => {
  const request = JSON.parse(line);
  if (request.method) record(request.method);
  if (request.result && pendingQuestion && request.id === pendingQuestion.id) {
    const { scope, note } = request.result.answers;
    if (scope.answers[0] !== 'Local' || note.answers[0] !== 'Check the fixture')
      throw new Error('Unexpected fixture answer');
    record('native/answered');
    notify('serverRequest/resolved', {
      threadId: pendingQuestion.threadId,
      requestId: pendingQuestion.id,
    });
    pendingQuestion = undefined;
    return;
  }
  if (request.result) {
    record('native/approval');
    record(`native/approval:${request.result.decision}`);
    if (request.id !== pendingApproval?.id) return;
    notify('serverRequest/resolved', {
      threadId: pendingApproval.threadId,
      requestId: pendingApproval.id,
    });
    pendingApproval = undefined;
    return;
  }

  const reply = (result) => emit({ id: request.id, result });
  const thread = threads.find(({ id }) => id === request.params?.threadId);
  switch (request.method) {
    case 'initialize':
      reply(composer ? { userAgent: 'omuvo/0.172.0 fixture' } : {});
      break;
    case 'thread/list':
      reply({ data: threads, nextCursor: null });
      break;
    case 'model/list':
      if (!composer) {
        emit({ id: request.id, error: { code: -32601, message: 'unsupported fixture method' } });
        break;
      }
      reply({
        nextCursor: null,
        data: [
          {
            model: 'fixture-text',
            displayName: 'Fixture Text',
            hidden: false,
            inputModalities: ['text'],
            supportedReasoningEfforts: [{ reasoningEffort: 'low' }, { reasoningEffort: 'high' }],
          },
          {
            model: 'fixture-vision',
            displayName: 'Fixture Vision',
            hidden: false,
            inputModalities: ['text', 'image'],
            supportedReasoningEfforts: [],
          },
        ],
      });
      break;
    case 'thread/start': {
      const created = {
        id: `native-new-${threads.length}`,
        cwd: workspace,
        preview: '',
        turns: [],
      };
      threads.push(created);
      reply({ thread: created });
      break;
    }
    case 'thread/read':
    case 'thread/resume':
      if (!thread) throw new Error('unknown fixture thread');
      reply({ thread });
      break;
    case 'turn/start': {
      if (!thread || active) throw new Error('unexpected native start');
      const text = request.params.input[0].text;
      if (composer && request.params.model) {
        record(`native/model:${request.params.model}:${request.params.effort ?? 'default'}`);
      }
      if (composer && request.params.input[1]?.type === 'image') {
        const url = request.params.input[1].url;
        if (typeof url !== 'string' || !url.startsWith('data:image/png;base64,'))
          throw new Error('missing normalized image');
        record('native/image-accepted');
      }
      if (text.startsWith('Retry the first workspace turn')) {
        record(`native/memory-turn:${JSON.stringify(text)}`);
        if (!rejectedFirstMemoryTurn) {
          rejectedFirstMemoryTurn = true;
          emit({ id: request.id, error: { code: -32000, message: 'fixture rejected first turn' } });
          break;
        }
      }
      turnCount += 1;
      const threadId = thread.id;
      const turn = { id: `native-turn-${turnCount}`, status: 'inProgress' };
      const itemId = `native-item-${turnCount}`;
      active = { threadId, turn, completesDuringStop: text === 'Complete during stop' };
      if (text === 'Lose confirmation after dispatch') {
        record(`native/unconfirmed-start:${turn.id}`);
        reply({});
        break;
      }
      notify('turn/started', { threadId, turn });
      if (composer && request.params.model) {
        notify('model/rerouted', { threadId, turnId: turn.id, toModel: 'fixture-routed' });
      }
      if (composer) {
        notify('item/completed', {
          threadId,
          turnId: turn.id,
          item: {
            id: `native-user-${turnCount}`,
            type: 'userMessage',
            content: [{ type: 'text', text }],
          },
        });
      }
      if (composer && text === 'Inspect local output') {
        for (const item of [
          {
            id: 'local-patch',
            type: 'fileChange',
            changes: [{ path: 'src/local.ts', diff: '@@ -1 +1 @@\n-before\n+local patch' }],
          },
          {
            id: 'missing-patch',
            type: 'fileChange',
            changes: [{ path: 'missing.txt' }],
          },
          {
            id: 'long-command',
            type: 'commandExecution',
            command: 'Truncated command',
            aggregatedOutput: 'Fixture log '.repeat(360) + 'hidden tail',
            status: 'cancelled',
          },
          {
            id: 'empty-command',
            type: 'commandExecution',
            command: 'Empty command',
            exitCode: 0,
          },
          {
            id: 'failed-command',
            type: 'commandExecution',
            command: 'Failed command',
            aggregatedOutput: 'Local error output',
            exitCode: 7,
            status: 'failed',
          },
        ]) {
          notify('item/completed', { threadId, turnId: turn.id, item });
        }
      }
      if (composer && text === 'Dock review') {
        notify('item/completed', {
          threadId,
          turnId: turn.id,
          item: { id: 'fixture-plan', type: 'plan', text: 'Review the fixture before continuing' },
        });
        notify('item/completed', {
          threadId,
          turnId: turn.id,
          item: {
            id: 'fixture-tool',
            type: 'commandExecution',
            command: 'Fixture tool',
            aggregatedOutput: 'Local tool output',
            exitCode: 0,
          },
        });
      }
      if (deferredStop) {
        const previous = deferredStop;
        deferredStop = undefined;
        emit({ id: previous.requestId, result: {} });
        notify('turn/completed', {
          threadId: previous.threadId,
          turn: { ...previous.turn, status: 'interrupted' },
        });
        notify('item/agentMessage/delta', {
          threadId: previous.threadId,
          turnId: previous.turn.id,
          itemId: previous.itemId,
          delta: 'Stale fixture output',
        });
      }
      notify('item/started', {
        threadId,
        turnId: turn.id,
        item: { id: itemId, type: 'agentMessage', text: '' },
      });
      notify('item/agentMessage/delta', {
        threadId,
        turnId: turn.id,
        itemId,
        delta:
          `Fixture turn ${turnCount}` +
          (text === 'approval' ? '\n\n```js\nconst fixtureValue = 42;\n```' : '') +
          (text === 'Reading position with approval'
            ? '\n\n' +
              Array.from(
                { length: 70 },
                (_, index) => `Reading position paragraph ${index + 1}`,
              ).join('\n\n')
            : ''),
      });
      if (readingHistory && text === 'Advance the live history window') {
        for (let index = 0; index < 6; index++) {
          notify('item/completed', {
            threadId,
            turnId: turn.id,
            item: {
              id: `${itemId}-long-${index}`,
              type: 'agentMessage',
              text: `History trim output ${index}\n\n` + 'x'.repeat(4000),
            },
          });
        }
      }
      reply({ turn });
      if (composer && text === 'Dock review') void requestApproval(threadId, turn, false);
      if (composer && text === 'Dock question') {
        pendingQuestion = { id: 10000 + turnCount, threadId };
        emit({
          id: pendingQuestion.id,
          method: 'item/tool/requestUserInput',
          params: {
            threadId,
            turnId: turn.id,
            itemId: 'fixture-question',
            questions: [
              {
                id: 'scope',
                question: 'Which scope?',
                options: [{ label: 'Local' }, { label: 'Other' }],
              },
              { id: 'note', question: 'What should we check?' },
            ],
          },
        });
      }
      if (text === 'Reading position with approval') {
        void continueEarlierItem(threadId, turn, itemId);
      }
      if (
        text === 'approval' ||
        text === 'activity approval' ||
        text === 'Reading position with approval'
      ) {
        void requestApproval(threadId, turn, text !== 'approval');
      }
      break;
    }
    case 'turn/interrupt': {
      if (!active || request.params.turnId !== active.turn.id || thread?.id !== active.threadId) {
        throw new Error('incorrect native stop');
      }
      const { threadId, turn } = active;
      record(`native/interrupt:${turn.id}`);
      if (active.completesDuringStop) {
        deferredStop = {
          requestId: request.id,
          threadId,
          turn,
          itemId: `native-item-${turnCount}`,
        };
        active = undefined;
        notify('turn/completed', { threadId, turn: { ...turn, status: 'completed' } });
        break;
      }
      active = undefined;
      reply({});
      notify('turn/completed', { threadId, turn: { ...turn, status: 'interrupted' } });
      break;
    }
    case 'thread/unsubscribe':
      if (!thread) throw new Error('unknown fixture thread');
      reply({ status: 'unsubscribed' });
      notify('thread/closed', { threadId: thread.id });
      break;
    default:
      if (request.id !== undefined)
        emit({ id: request.id, error: { code: -32601, message: 'unsupported fixture method' } });
  }
});
