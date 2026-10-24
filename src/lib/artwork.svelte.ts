// Album art for the track list and the player. Thumbnails come from OpenCrate's
// cache on disk; a track not cached yet has its cover read from the audio
// file, shrunk here to a small JPEG and saved to the cache, so the next
// start doesn't open the file again. Kept in memory for the session too.
import { SvelteMap } from "svelte/reactivity";
import { artworkCacheClear, thumbSave, trackThumb } from "$lib/api";

/** Thumbnail URL per track id; null = the track has no artwork. */
export const thumbs = new SvelteMap<number, string | null>();

const SIZE = 48; // pixels: 2x a 24 px cell, sharp on Retina screens
const LIMIT = 3000; // thumbnails kept in memory (a few KB each)
const PARALLEL = 6; // cached thumbnails are cheap; misses take longer

let queue: number[] = [];
let running = 0;

/** Shrink image bytes to a `size` px square JPEG (cropped to fill);
 * null if they aren't an image the webview can read. */
async function shrink(bytes: Uint8Array, size: number): Promise<Blob | null> {
  if (bytes.byteLength === 0) return null;
  try {
    const bitmap = await createImageBitmap(new Blob([bytes as BlobPart]));
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    const side = Math.min(bitmap.width, bitmap.height);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, size, size);
    bitmap.close();
    return await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/jpeg", 0.85));
  } catch {
    return null;
  }
}

/** A track's album art at `size` px as an object URL (null = none): from
 * the cache, or made now and cached. The caller revokes the URL. */
export async function loadThumb(trackId: number, size: number): Promise<string | null> {
  const reply = new Uint8Array(await trackThumb(trackId, size));
  const kind = reply[0];
  const body = reply.subarray(1);
  if (kind === 1) return URL.createObjectURL(new Blob([body as BlobPart], { type: "image/jpeg" }));
  if (kind !== 2) return null;
  const blob = await shrink(body, size);
  // Cache the result, including "no artwork"; failing to cache is harmless.
  const jpeg = blob ? new Uint8Array(await blob.arrayBuffer()) : new Uint8Array();
  void thumbSave(trackId, size, jpeg).catch(() => {});
  return blob ? URL.createObjectURL(blob) : null;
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
        url = await loadThumb(id, SIZE);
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

/** Clear cached album art (all, or these playlists' tracks); the list
 * shows the covers again as they're re-read from the files. */
export async function clearArtworkCache(playlists: number[] | null): Promise<void> {
  const ids = await artworkCacheClear(playlists);
  const drop = ids === null ? [...thumbs.keys()] : ids;
  for (const id of drop) {
    const url = thumbs.get(id);
    if (url) URL.revokeObjectURL(url);
    thumbs.delete(id);
  }
}
