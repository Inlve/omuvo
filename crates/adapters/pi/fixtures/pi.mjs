#!/usr/bin/env node
import { appendFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

const args = process.argv.slice(2);
const option = (flag) => args[args.indexOf(flag) + 1];
if (args.includes('--version')) {
  console.log('1.9.0');
  process.exit(0);
}

const sessionId = option('--session-id');
const sessionFile = join(option('--session-dir'), `2026-01-01T00-00-00_${sessionId}.jsonl`);
const journal = join(option('--agent-dir'), 'rpc-journal');
const output = (frame) => process.stdout.write(JSON.stringify(frame) + '\n');
const reply = (command, data) =>
  output({ type: 'response', command: command.type, id: command.id, success: true, data });
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
let user;
for await (const line of lines) {
  const command = JSON.parse(line);
  appendFileSync(journal, command.type + '\n');
  switch (command.type) {
    case 'get_state':
      reply(command, { sessionId, sessionFile, isStreaming: false, isCompacting: false });
      break;
    case 'get_entries':
      reply(command, { entries: user ? [user] : [], leafId: user?.id ?? null });
      if (user?.message.content === 'simulate premature exit') {
        await new Promise((resolve) => process.stdout.write('', resolve));
        process.exit(0);
      }
      if (user) output({ type: 'agent_end', willRetry: true });
      break;
    case 'prompt':
      user = {
        id: '10000000',
        parentId: null,
        type: 'message',
        message: { role: 'user', content: command.message },
      };
      reply(command, { disposition: 'started' });
      output({ type: 'message_end', message: user.message });
      break;
    case 'abort':
      reply(command, {});
      output({ type: 'agent_settled', aborted: true });
      break;
    default:
      process.exit(2);
  }
}
