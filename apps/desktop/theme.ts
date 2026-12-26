import { randomUUID } from 'node:crypto';
import { lstatSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { validateDesktopProfile } from './security.ts';

type Theme = 'dark' | 'light' | 'system';

export function isTheme(value: unknown): value is Theme {
  return value === 'dark' || value === 'light' || value === 'system';
}

export function readTheme(directory: string): Theme {
  try {
    const path = join(validateDesktopProfile(directory), 'theme');
    const file = lstatSync(path);
    if (!file.isFile() || file.size > 6) return 'dark';
    const value = readFileSync(path, 'utf8');
    return isTheme(value) ? value : 'dark';
  } catch {
    return 'dark';
  }
}

export function saveTheme(directory: string, value: Theme) {
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  validateDesktopProfile(directory);
  const temporary = join(directory, 'theme-' + randomUUID());
  writeFileSync(temporary, value, { mode: 0o600, flag: 'wx' });
  try {
    renameSync(temporary, join(directory, 'theme'));
  } catch (error) {
    unlinkSync(temporary);
    throw error;
  }
}
