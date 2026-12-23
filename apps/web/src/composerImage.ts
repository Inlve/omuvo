import { MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION } from '@omuvo/protocol/v1';
import type { ImageAttachment } from './composerDraft';

export async function normalizeImage(file: File): Promise<ImageAttachment> {
  if (file.size > 8 * 1024 * 1024) throw new Error();
  const image = await createImageBitmap(file);
  try {
    let scale = Math.min(1, MAX_IMAGE_DIMENSION / Math.max(image.width, image.height));
    const canvas = document.createElement('canvas');
    const context = canvas.getContext('2d');
    if (!context || !image.width || !image.height) throw new Error();
    for (let attempt = 0; attempt < 9; attempt++) {
      canvas.width = Math.max(1, Math.floor(image.width * scale));
      canvas.height = Math.max(1, Math.floor(image.height * scale));
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL('image/png');
      const prefix = 'data:image/png;base64,';
      if (!data.startsWith(prefix)) throw new Error();
      const pngBase64 = data.slice(prefix.length);
      const padding = pngBase64.endsWith('==') ? 2 : pngBase64.endsWith('=') ? 1 : 0;
      if ((pngBase64.length * 3) / 4 - padding <= MAX_IMAGE_BYTES) {
        return {
          id: crypto.randomUUID(),
          kind: 'image',
          name: file.name,
          pngBase64,
          scaled: scale < 1,
        };
      }
      scale *= 0.65;
    }
    throw new Error();
  } finally {
    image.close();
  }
}
