#!/usr/bin/env node
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { appendFileSync, existsSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout } from 'node:timers/promises';

const args = process.argv.slice(2);
const options = [
  '--bare',
  '--safe-mode',
  '--print',
  '--verbose',
  '--input-format',
  '--output-format',
  '--include-partial-messages',
  '--replay-user-messages',
  '--disable-slash-commands',
  '--tools',
  '--permission-mode',
  '--permission-prompts',
  '--setting-sources',
  '--strict-mcp-config',
  '--mcp-config',
];

if (args[0] === '--help') {
  console.log([...options, '--session-id', '-r, --resume'].join('\n'));
  process.exit(0);
}
for (const flag of options) assert.ok(args.includes(flag));
const option = (flag) => args[args.indexOf(flag) + 1];
assert.equal(option('--tools'), '');
assert.equal(option('--permission-mode'), 'dontAsk');
assert.equal(option('--permission-prompts'), 'none');
assert.equal(option('--setting-sources'), 'user');
assert.equal(option('--mcp-config'), '{"mcpServers":{}}');
assert.equal(process.env.DISABLE_TELEMETRY, '1');
const resume = args.includes('--resume');
const session = option(resume ? '--resume' : '--session-id');
const cwd = process.cwd();
const directory = join(process.env.CLAUDE_CONFIG_DIR, 'projects', cwd.replace(/[^a-z0-9]/gi, '-'));
const transcript = join(directory, `${session}.jsonl`);
assert.equal(existsSync(transcript), resume);
appendFileSync(join(process.env.CLAUDE_CONFIG_DIR, 'fixture-pids'), process.pid + '\n');
const lines = createInterface({ input: process.stdin });
let previous;
let count = 0;
for await (const line of lines) {
  const frame = JSON.parse(line);
  assert.equal(frame.session_id, session);
  await turn(frame);
  previous = frame.uuid;
  count++;
}
appendFileSync(join(process.env.CLAUDE_CONFIG_DIR, 'fixture-exits'), process.pid + '\n');

async function turn(frame) {
  const prompt = frame.message.content[0].text;
  const emit = (event) => console.log(JSON.stringify({ session_id: session, ...event }));
  const terminal = (failed, turnId = frame.uuid) =>
    emit({
      type: 'result',
      subtype: failed ? 'error_during_execution' : 'success',
      is_error: failed,
      user_message_uuid: turnId,
    });
  if (prompt === 'reject') {
    terminal(true);
    process.exit(1);
  }
  if (prompt === 'wrong-id') {
    emit({ type: 'system', subtype: 'init', session_id: randomUUID() });
    process.exit(1);
  }
  if (prompt === 'oversized-frame') {
    emit({ type: 'stream_event', padding: 'x'.repeat(2 * 1024 * 1024) });
    process.exit(1);
  }
  if (prompt === 'no-terminal') {
    process.exit(1);
  }
  const record = (data) =>
    appendFileSync(
      transcript,
      JSON.stringify({
        cwd,
        sessionId: session,
        timestamp: '2026-12-22T00:00:00Z',
        ...data,
      }) + '\n',
    );
  mkdirSync(directory, { recursive: true });
  record({ type: 'user', uuid: frame.uuid, message: frame.message });
  if (prompt === 'exit before echo') {
    process.exit(1);
  }
  emit(frame);
  if (prompt === 'exit after echo') {
    await new Promise((resolve) => process.stdout.write('', resolve));
    process.exit(1);
  }
  if (prompt === 'wait') {
    await setTimeout(30_000);
  }
  if (prompt === 'conformance wait') {
    const gate = join(process.env.CLAUDE_CONFIG_DIR, 'conformance-continue');
    const deadline = Date.now() + 10_000;
    while (!existsSync(gate)) {
      assert.ok(Date.now() < deadline, 'conformance gate was never opened');
      await setTimeout(10);
    }
  }
  const text = count > 0 ? 'reused turn' : resume ? 'resumed turn' : 'new turn';
  emit({
    type: 'stream_event',
    user_message_uuid: frame.uuid,
    api_message_id: frame.uuid,
    event: { type: 'message_start' },
  });
  if (prompt === 'late') {
    assert.ok(previous);
    terminal(false, previous);
    emit({
      type: 'stream_event',
      api_message_id: previous,
      event: { type: 'content_block_delta', delta: { type: 'text_delta', text: 'stale output' } },
    });
  }
  emit({
    type: 'stream_event',
    api_message_id: frame.uuid,
    event: { type: 'content_block_delta', delta: { type: 'thinking_delta', thinking: 'private' } },
  });
  emit({
    type: 'stream_event',
    api_message_id: frame.uuid,
    event: { type: 'content_block_delta', delta: { type: 'text_delta', text } },
  });
  const message = {
    role: 'assistant',
    content: [
      { type: 'thinking', thinking: 'private' },
      { type: 'text', text },
    ],
    stop_reason: 'end_turn',
  };
  const attachment = randomUUID();
  const metadata = randomUUID();
  const thinking = randomUUID();
  record({
    type: 'attachment',
    uuid: attachment,
    parentUuid: frame.uuid,
    attachment: { text: 'private attachment' },
  });
  record({
    type: 'user',
    uuid: metadata,
    parentUuid: attachment,
    isMeta: true,
    message: { role: 'user', content: 'private metadata' },
  });
  record({
    type: 'assistant',
    uuid: thinking,
    parentUuid: metadata,
    message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'private' }] },
  });
  record({ type: 'assistant', uuid: randomUUID(), parentUuid: thinking, message });
  record({ type: 'assistant', uuid: randomUUID(), parentUuid: randomUUID(), message });
  record({
    type: 'assistant',
    uuid: randomUUID(),
    parentUuid: thinking,
    isSidechain: true,
    message,
  });
  emit({ type: 'assistant', user_message_uuid: frame.uuid, message });
  terminal(false);
}
