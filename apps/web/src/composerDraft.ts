import { MAX_PROMPT_BYTES } from '@omuvo/protocol/v1';

export type SendShortcut = 'enter' | 'modifier-enter';

export const emptyAttachments: readonly Attachment[] = [];
const maxAttachments = 4;
const encoder = new TextEncoder();

export type ImageAttachment = {
  id: string;
  name: string;
  pngBase64: string;
  scaled: boolean;
  kind: 'image';
};

export type Attachment =
  { id: string; name: string; content: string; kind: 'text' | 'directory' } | ImageAttachment;

export interface DraftInput {
  text: string;
  attachments: readonly Attachment[];
}

export function restoreFailedInput<
  Input extends DraftInput & { importing?: boolean; attachmentError?: string },
>(submitted: Input, editing?: Input): Input {
  if (!editing) return submitted;
  if (editing.text || editing.attachments.length || editing.importing || editing.attachmentError)
    return editing;
  return { ...editing, text: submitted.text, attachments: submitted.attachments };
}

export function preparePrompt(input: DraftInput, memory?: string) {
  return [
    input.text,
    ...input.attachments.flatMap((attachment) =>
      attachment.kind === 'image' ? [] : [attachment.content],
    ),
    ...(memory ? [memory] : []),
  ]
    .filter(Boolean)
    .join('\n\n');
}

export function validPrompt(text: string) {
  return (
    text.isWellFormed() && text.trim().length > 0 && encoder.encode(text).length <= MAX_PROMPT_BYTES
  );
}

export function appendAttachments(previous: readonly Attachment[], additions: Attachment[]) {
  const combined = [...previous, ...additions];
  if (
    combined.length > maxAttachments ||
    combined.filter(({ kind }) => kind === 'image').length > 1
  ) {
    return undefined;
  }
  return combined;
}

type UserFile = File & { webkitRelativePath?: string };

export function listDirectory(files: readonly Pick<UserFile, 'webkitRelativePath'>[]) {
  const names = [];
  for (const { webkitRelativePath = '' } of files.slice(0, 2000)) {
    const [, ...parts] = webkitRelativePath.split('/');
    if (
      !parts.length ||
      parts.some((part) => !part || part.startsWith('.') || /[\p{Cc}\\]/u.test(part))
    )
      continue;
    names.push(parts.join('/'));
    if (names.length === 40) break;
  }
  return names;
}

export async function readAttachments(
  files: readonly UserFile[],
  selection: 'files' | 'directory',
  label: (kind: 'file' | 'directory', name: string) => string,
  readImage?: (file: File) => Promise<ImageAttachment>,
): Promise<Attachment[]> {
  if (selection === 'directory') {
    const names = listDirectory(files);
    if (!names.length) throw new Error();
    const name = files[0].webkitRelativePath?.split('/')[0] || 'Directory';
    return [
      {
        id: crypto.randomUUID(),
        kind: 'directory',
        name,
        content: [label('directory', name), ...names].join('\n'),
      },
    ];
  }
  if (files.length > maxAttachments) throw new Error();
  const images = files.filter(({ type }) => type.startsWith('image/'));
  if (images.length > 1 || (images.length && !readImage)) throw new Error();
  return Promise.all(
    files.map(async (file): Promise<Attachment> => {
      if (file.type.startsWith('image/')) {
        if (!readImage || !['image/png', 'image/jpeg', 'image/webp'].includes(file.type))
          throw new Error();
        return readImage(file);
      }
      if (file.size > 4096) throw new Error();
      const text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
      if (!text.trim() || text.includes('\0')) throw new Error();
      return {
        id: crypto.randomUUID(),
        kind: 'text',
        name: file.name,
        content: label('file', file.name) + '\n' + text,
      };
    }),
  );
}
