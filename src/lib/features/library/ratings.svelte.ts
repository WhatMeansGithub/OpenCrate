// Star ratings set in the track list. Clicks are shown at once and saved
// together a moment later, so rating many tracks makes one backup per
// library instead of one per click.
import { setRatings } from "$lib/api";
import { flash } from "$lib/status.svelte";

/** Ratings set here but not re-read from the library yet, by
 * `key(sourceId, location)` (per library: the same file can be in both).
 * Dropped when the list reloads from the library (`forgetSaved`), so a
 * change made later in Rekordbox or Engine DJ shows. */
export const ratingOverrides: Record<string, number> = $state({});

/** Waiting to be saved: library (source id) → location → stars. */
const pending = new Map<number, Map<string, number>>();
let timer: ReturnType<typeof setTimeout> | undefined;

/** The override key for a file in one library. */
export const key = (sourceId: number, location: string) => `${sourceId}|${location}`;

/** Rate a track shown in library `sourceId` (0 clears). */
export function rate(sourceId: number, location: string, stars: number) {
  ratingOverrides[key(sourceId, location)] = stars;
  if (!pending.has(sourceId)) pending.set(sourceId, new Map());
  pending.get(sourceId)!.set(location, stars);
  clearTimeout(timer);
  timer = setTimeout(flush, 1500);
}

async function flush() {
  const batches: [number, [string, number][]][] = [...pending].map(([id, m]) => [id, [...m]]);
  pending.clear();
  for (const [sourceId, batch] of batches) await save(sourceId, batch);
}

async function save(sourceId: number, batch: [string, number][]) {
  if (!batch.length) return;
  try {
    const saved = await setRatings(sourceId, batch);
    const what = batch.length === 1 ? "Rating" : `${batch.length} ratings`;
    let text = `${what} saved in ${saved.saved_in.join(" and ")}`;
    if (saved.waiting_for.length) {
      text += `; ${saved.waiting_for.join(" and ")} is open, so it gets them with the next two-way sync`;
    }
    flash(text, 7000);
  } catch (e) {
    for (const [location] of batch) delete ratingOverrides[key(sourceId, location)];
    flash(`Ratings not saved: ${e}`, 10000);
  }
}

/** The list is reloading from OpenCrate's database: show what it holds, except
 * ratings still waiting to be saved. */
export function forgetSaved() {
  const waiting = new Set([...pending].flatMap(([id, m]) => [...m.keys()].map((l) => key(id, l))));
  for (const k of Object.keys(ratingOverrides)) {
    if (!waiting.has(k)) delete ratingOverrides[k];
  }
}
