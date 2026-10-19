// Album art for the track list and the player. Covers are read from the
// audio files on demand (only for rows in view, a few at a time) and
// shrunk by the webview to small thumbnails, kept for the session.
import { SvelteMap } from "svelte/reactivity";
import { trackArtwork } from "$lib/api";

/** Thumbnail URL per track id; null = the track has no artwork. */
export const thumbs = new SvelteMap<number, string | null>();

const SIZE = 48; // pixels: 2x a 24 px cell, sharp on Retina screens
const LIMIT = 3000; // thumbnails kept (a few KB each)
const PARALLEL = 3;

let queue: number[] = [];
let running = 0;

/** Shrink image bytes to a `size` px square JPEG (cropped to fill);
 * null if they aren't an image the webview can read. */
export async function shrink(bytes: ArrayBuffer, size: number): Promise<string | null> {
  if (bytes.byteLength === 0) return null;
  try {
    const bitmap = await createImageBitmap(new Blob([bytes]));
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    const side = Math.min(bitmap.width, bitmap.height);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, size, size);
    bitmap.close();
    const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/jpeg", 0.85));
    return blob ? URL.createObjectURL(blob) : null;
  } catch {
    return null;
  }
}

/** Fetch thumbnails for these tracks (the rows in view), dropping
 * requests for rows scrolled away. */
export function wantThumbs(ids: number[]) {
  queue = ids.filter((id) => !thumbs.has(id));
  for (let i = running; i < PARALLEL; i++) void pump();
}

async function pump() {
  running++;
  try {
    let id: number | undefined;
    while ((id = queue.shift()) !== undefined) {
      if (thumbs.has(id)) continue;
      let url: string | null = null;
      try {
        url = await shrink(await trackArtwork(id), SIZE);
      } catch {
        // Missing file or unreadable tags: no artwork.
      }
      thumbs.set(id, url);
      evict();
    }
  } finally {
    running--;
  }
}

/** Forget the oldest thumbnails beyond the limit. */
function evict() {
  while (thumbs.size > LIMIT) {
    const [oldest, url] = thumbs.entries().next().value as [number, string | null];
    if (url) URL.revokeObjectURL(url);
    thumbs.delete(oldest);
  }
}
