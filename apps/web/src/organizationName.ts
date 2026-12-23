import { MAX_SAVED_LABEL_BYTES } from '@omuvo/protocol/v1';

const encoder = new TextEncoder();

export function organizationNameIssue(name: string) {
  if (/\p{Cc}/u.test(name)) return 'control';
  if (!/\P{White_Space}/u.test(name)) return 'empty';
  if (encoder.encode(name).byteLength > MAX_SAVED_LABEL_BYTES) return 'length';
  return undefined;
}

export function trimOrganizationName(name: string) {
  return name.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
}
