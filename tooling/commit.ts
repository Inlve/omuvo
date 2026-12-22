import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

const conventionalType = '(?:feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)';
const conventionalHeader = new RegExp(
  `^${conventionalType}(?:\\([a-z0-9@][a-z0-9@./_-]*\\))?!?: \\S.*$`,
  'u',
);
const branchName =
  /^(?:feature|fix|docs|style|refactor|perf|test|build|ci|chore|revert)\/[a-z0-9]+(?:-[a-z0-9]+)*$/u;
const fullObjectId = /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/u;
const expectedHeader = 'Expected type(scope)!: description (scope and ! are optional).';

export function hasConventionalHeader(message: string): boolean {
  const header = message.replace(/^(?:[ \t]*\r?\n)*/u, '').split(/\r?\n/u, 1)[0] ?? '';
  return conventionalHeader.test(header);
}

export function hasConventionalBranch(ref: string): boolean {
  return branchName.test(ref);
}

function checkBranch(ref: string): void {
  if (!hasConventionalBranch(ref)) {
    throw new Error('Expected a task branch such as feature/session-list or fix/reconnect.');
  }
}

function checkFile(path: string): void {
  const message = execFileSync('git', ['stripspace', '--strip-comments'], {
    input: readFileSync(path),
    encoding: 'utf8',
  });
  if (!hasConventionalHeader(message)) {
    throw new Error(expectedHeader);
  }
}

function checkRange(base: string, head: string): void {
  if (!fullObjectId.test(base) || !fullObjectId.test(head)) {
    throw new Error('Commit range requires full base and head object IDs.');
  }
  const history = execFileSync(
    'git',
    [
      'log',
      '--no-merges',
      '--no-show-signature',
      '-z',
      '--format=%H%x00%B',
      `${base}..${head}`,
      '--',
    ],
    { encoding: 'utf8' },
  );
  const fields = history.split('\0');
  const invalid: string[] = [];
  for (let index = 0; index < fields.length - 1; index += 2) {
    const id = fields[index];
    if (!id || !fullObjectId.test(id)) {
      throw new Error('Unexpected Git history format.');
    }
    if (!hasConventionalHeader(fields[index + 1] ?? '')) {
      invalid.push(id);
    }
  }
  if (invalid.length > 0) {
    throw new Error(`Invalid subjects for commits ${invalid.join(', ')}. ${expectedHeader}`);
  }
}

if (import.meta.main) {
  const [mode, first, second, ...extra] = process.argv.slice(2);
  try {
    if (mode === 'branch' && first !== undefined && second === undefined) {
      checkBranch(first);
    } else if (mode === 'file' && first && second === undefined) {
      checkFile(first);
    } else if (mode === 'range' && first && second && extra.length === 0) {
      checkRange(first, second);
    } else {
      throw new Error(
        'Usage: node tooling/commit.ts branch <ref> | file <path> | range <base-sha> <head-sha>',
      );
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  }
}
