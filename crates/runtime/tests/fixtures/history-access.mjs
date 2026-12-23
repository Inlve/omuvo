#!/usr/bin/env node
import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const dataPath = __OMUVO_DATA__;
const journal = __OMUVO_JOURNAL__;
const emit = (frame) => console.log(JSON.stringify(frame));
const loaded = new Map();
const replyAfterCapture = (reply, result, held) => {
  if (!held) {
    reply(result);
    return;
  }
  writeFileSync(dataPath + '.captured', '');
  const deadline = Date.now() + 5000;
  const poll = setInterval(() => {
    if (!existsSync(dataPath + '.release') && Date.now() < deadline) return;
    clearInterval(poll);
    reply(result);
  }, 10);
};
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  const data = JSON.parse(readFileSync(dataPath, 'utf8'));
  const reply = (result) => emit({ id, result });
  const thread = data.find((item) => item.id === params?.threadId);
  switch (method) {
    case 'initialize':
      reply({});
      break;
    case 'initialized':
      break;
    case 'thread/list': {
      const start = Number(params.cursor ?? 0);
      const end = Math.min(start + params.limit, data.length);
      replyAfterCapture(
        reply,
        { data: data.slice(start, end), nextCursor: end < data.length ? String(end) : null },
        data.some((item) => item.fixtureHold === method),
      );
      break;
    }
    case 'thread/read':
      assert.ok(thread);
      replyAfterCapture(reply, { thread }, thread.fixtureHold === method);
      break;
    case 'thread/resume':
      assert.ok(thread);
      assert.equal(loaded.has(thread.id), false);
      appendFileSync(journal, 'resume\n');
      loaded.set(thread.id, JSON.stringify(thread.turns));
      reply({ thread });
      break;
    case 'thread/unsubscribe':
      assert.ok(thread);
      appendFileSync(journal, 'release\n');
      loaded.delete(thread.id);
      reply({ status: 'notLoaded' });
      break;
    case 'turn/start': {
      assert.ok(thread);
      assert.equal(loaded.get(thread.id), JSON.stringify(thread.turns));
      appendFileSync(journal, 'send\n');
      const turnId = `local-${thread.turns.length}`;
      const turn = {
        id: turnId,
        status: 'completed',
        items: [
          { id: `user-${turnId}`, type: 'userMessage', content: params.input },
          { id: `answer-${turnId}`, type: 'agentMessage', text: 'local response' },
        ],
      };
      thread.turns.push(turn);
      thread.updatedAt += 1;
      loaded.set(thread.id, JSON.stringify(thread.turns));
      writeFileSync(dataPath, JSON.stringify(data));
      emit({
        method: 'turn/started',
        params: { threadId: thread.id, turn: { ...turn, status: 'inProgress' } },
      });
      for (const item of turn.items) {
        emit({ method: 'item/completed', params: { threadId: thread.id, turnId, item } });
      }
      reply({ turn });
      emit({ method: 'turn/completed', params: { threadId: thread.id, turn } });
      break;
    }
    default:
      assert.fail(`unexpected method ${method}`);
  }
}
