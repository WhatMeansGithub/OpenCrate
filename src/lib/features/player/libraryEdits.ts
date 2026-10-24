// Cue, loop and grid edits made in the player go into the DJ library on
// their own (as ratings do): a moment after the last change, into the
// library the track was read from, and the others too if that's the
// primary library, each backed up first. A library whose app is open gets
// them when it closes (or when OpenCrate next starts).
import { savePendingEdits, saveTrackEdits, type EditsSaved } from "$lib/api";
import { flash } from "$lib/status.svelte";
import { decks } from "./playback.svelte";

const waiting = new Set<number>();
let timer: ReturnType<typeof setTimeout> | undefined;

/** Save this track's edits into its library soon. */
export function saveToLibrarySoon(trackId: number) {
  waiting.add(trackId);
  clearTimeout(timer);
  timer = setTimeout(() => void flush(), 2500);
}

async function flush() {
  const ids = [...waiting];
  waiting.clear();
  if (!ids.length) return;
  try {
    report(await saveTrackEdits(ids));
  } catch (e) {
    flash(`Cue and grid edits not saved: ${e}`, 10000);
  }
}

/** Save what waited for an app to close (at startup, and when one closes). */
export async function saveWaiting() {
  try {
    const saved = await savePendingEdits();
    if (saved.saved_in.length) report(saved);
    else settle(saved);
  } catch (e) {
    flash(`Cue and grid edits not saved: ${e}`, 10000);
  }
}

function report(saved: EditsSaved) {
  settle(saved);
  const parts: string[] = [];
  if (saved.saved_in.length) parts.push(`saved in ${saved.saved_in.join(" and ")}`);
  if (saved.waiting_for.length) parts.push(`${saved.waiting_for.join(" and ")} is open: saved when it closes`);
  if (parts.length) flash(`Cue and grid edits ${parts.join("; ")}`, 7000);
  // The libraries changed: read them again.
  if (saved.saved_in.length) window.dispatchEvent(new Event("krate:libraries-changed"));
}

/** Decks showing a settled track drop their EDITED tag. */
function settle(saved: EditsSaved) {
  for (const d of decks) {
    const t = d.loaded?.track;
    if (t && saved.settled.includes(t.location)) {
      t.edited.cues = t.edited.loops = t.edited.beatgrid = false;
    }
  }
}
