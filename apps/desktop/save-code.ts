import { writeFile } from 'node:fs/promises';
import { isAbsolute } from 'node:path';
import type { PlatformActionResult } from '@omuvo/platform';

const maxCodeBytes = 256 * 1024;

export async function saveCodeToSelectedFile({
  text,
  select,
  isAuthorized,
}: {
  text: unknown;
  select: () => Promise<{ canceled: boolean; filePath?: string }>;
  isAuthorized: () => boolean;
}): Promise<PlatformActionResult> {
  if (!isAuthorized()) return 'unavailable';
  if (typeof text !== 'string' || !text.length || text.length > maxCodeBytes) return 'failed';
  if (Buffer.byteLength(text) > maxCodeBytes) return 'failed';
  try {
    const result = await select();
    if (result.canceled || !result.filePath) return 'cancelled';
    if (!isAuthorized() || !isAbsolute(result.filePath)) return 'unavailable';
    await writeFile(result.filePath, text, { encoding: 'utf8', flag: 'wx', mode: 0o600 });
    return 'succeeded';
  } catch {
    return 'failed';
  }
}
