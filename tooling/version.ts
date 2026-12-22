import { execFileSync } from 'node:child_process';
import { globSync, readFileSync, writeFileSync } from 'node:fs';
import semver from 'semver';

function read(file: string) {
  return readFileSync(file, 'utf8');
}

function manifest(file: string) {
  const value: unknown = JSON.parse(read(file));
  if (
    typeof value !== 'object' ||
    !value ||
    !('version' in value) ||
    typeof value.version !== 'string'
  ) {
    throw new Error(`Missing version in ${file}`);
  }
  return { ...value, version: value.version };
}

export function canonical(version: string) {
  if (semver.valid(version) !== version)
    throw new Error(`Expected canonical SemVer, got ${version}`);
  return version;
}

export function nextVersion(current: string, target: string) {
  const next =
    target === 'major' || target === 'minor' || target === 'patch'
      ? semver.inc(current, target)
      : canonical(target);
  if (!next || !semver.gt(next, current)) throw new Error('Version must increase');
  return next;
}

export function releaseNotes(log: string, version: string, tag: string) {
  if (tag !== 'v' + canonical(version)) throw new Error(`Expected tag v${version}`);
  const sections = log.split(/^## /m).filter((section) => section.split('\n')[0] === version);
  const notes = sections[0]?.slice(version.length).trim();
  if (sections.length !== 1 || !notes) throw new Error(`Missing or duplicate notes for ${version}`);
  return notes;
}

function check() {
  const version = canonical(manifest('package.json').version);
  const files = ['package.json', ...globSync(['apps/*/package.json', 'packages/*/package.json'])];
  for (const file of files) {
    if (manifest(file).version !== version) throw new Error(`Version mismatch in ${file}`);
  }
  const metadata = JSON.parse(
    execFileSync(
      'cargo',
      ['metadata', '--no-deps', '--locked', '--offline', '--format-version', '1'],
      {
        encoding: 'utf8',
      },
    ),
  ) as {
    packages: { id: string; name: string; version: string }[];
    workspace_members: string[];
  };
  for (const crate of metadata.packages) {
    if (metadata.workspace_members.includes(crate.id) && crate.version !== version)
      throw new Error(`Version mismatch in ${crate.name}`);
  }
  const cargo = read('Cargo.toml');
  const line = `[workspace.package]\nversion = "${version}"`;
  if (!cargo.includes(line)) throw new Error('Cargo workspace version mismatch');
  return { version, files, cargo, line };
}

function run() {
  const [command, target, ...extra] = process.argv.slice(2);
  const { version, files, cargo, line } = check();
  if (command === 'check' && !target) {
    console.log(`omuvo ${version} · ${files.length} package manifests and Cargo workspace aligned`);
    return;
  }
  if (extra.length || !target) throw new Error('Provide a single version or tag');
  const log = read('CHANGELOG.md');
  if (command === 'release') {
    console.log(releaseNotes(log, version, target));
    return;
  }
  if (command !== 'bump') throw new Error('Expected check, bump or release');
  const next = nextVersion(version, target);
  if (!/^## Unreleased\n+[^#\s]/m.test(log)) throw new Error('Add notes under ## Unreleased first');
  const updatedLog = log.replace(/^## Unreleased$/m, `## Unreleased\n\n## ${next}`);
  releaseNotes(updatedLog, next, 'v' + next);
  const changes = new Map<string, string>();
  for (const file of files) {
    changes.set(file, JSON.stringify({ ...manifest(file), version: next }, null, 2) + '\n');
  }
  changes.set('Cargo.toml', cargo.replace(line, line.replace(version, next)));
  changes.set('CHANGELOG.md', updatedLog);
  const originals = new Map([...changes.keys(), 'Cargo.lock'].map((file) => [file, read(file)]));
  try {
    for (const [file, content] of changes) writeFileSync(file, content);
    execFileSync('cargo', ['metadata', '--offline', '--format-version', '1'], { stdio: 'ignore' });
    check();
  } catch (error) {
    for (const [file, content] of originals) writeFileSync(file, content);
    throw error;
  }
  console.log(`Updated ${version} to ${next}. Review changes before committing.`);
}

if (import.meta.main) run();
