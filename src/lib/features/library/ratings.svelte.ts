// Star ratings set in the track list. Clicks are shown at once and saved
// together a moment later, so rating many tracks makes one backup per
// library instead of one per click.
import { setRatings } from "$lib/api";
import { flash } from "$lib/status.svelte";

/** Ratings set here but not re-read from the library yet, by location.
 * Dropped when the list reloads from the library (`forgetSaved`), so a
 * change made later in Rekordbox or Engine DJ shows. */
export const ratingOverrides: Record<string, number> = $state({});

const pending = new Map<string, number>();
let timer: ReturnType<typeof setTimeout> | undefined;

/** Rate a track (0 clears). */
export function rate(location: string, stars: number) {
  ratingOverrides[location] = stars;
  pending.set(location, stars);
  clearTimeout(timer);
  timer = setTimeout(flush, 1500);
}

async function flush() {
  const batch = [...pending];
  pending.clear();
  if (!batch.length) return;
  try {
    const saved = await setRatings(batch);
    const what = batch.length === 1 ? "Rating" : `${batch.length} ratings`;
    let text = `${what} saved in ${saved.saved_in.join(" and ")}`;
    if (saved.waiting_for.length) {
      text += `; ${saved.waiting_for.join(" and ")} is open, so it gets them with the next two-way sync`;
    }
    flash(text, 7000);
  } catch (e) {
    for (const [location] of batch) delete ratingOverrides[location];
    flash(`Ratings not saved: ${e}`, 10000);
  }
}

/** The list is reloading from Krate's database: show what it holds, except
 * ratings still waiting to be saved. */
export function forgetSaved() {
  for (const location of Object.keys(ratingOverrides)) {
    if (!pending.has(location)) delete ratingOverrides[location];
  }
}
