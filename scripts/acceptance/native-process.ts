import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';

export async function installPidWrapper(
  executable: string,
  realExecutable: string,
  journal: string,
  modeFlags: '--print|-p' | '--mode',
) {
  const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";
  await writeFile(
    executable,
    [
      '#!/bin/sh',
      'for arg do',
      '  case "$arg" in',
      '    ' + modeFlags + ')',
      '      printf \'%s\\n\' "$$" >> ' + quote(journal) + ' || exit 1',
      '      break ;;',
      '  esac',
      'done',
      'exec ' + quote(realExecutable) + ' "$@"',
      '',
    ].join('\n'),
    { mode: 0o700 },
  );
}

export async function readPids(journal: string) {
  const entries = (await readFile(journal, 'utf8')).trim().split('\n');
  assert.ok(entries.every((entry) => /^[1-9][0-9]*$/u.test(entry)));
  return entries.map(Number);
}

export function alive(pid: number) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ESRCH') return false;
    throw error;
  }
}

export async function waitForExit(pid: number, timeout = 5_000) {
  const deadline = Date.now() + timeout;
  while (alive(pid) && Date.now() < deadline) await delay(50);
  assert.equal(alive(pid), false, 'Expected tracked Agent process ' + pid + ' to exit');
}
