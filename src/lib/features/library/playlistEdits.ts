// Playlist edits made in OpenCrate. The sidebar and track list show an edit at
// once; this saves it into the library (and the others if it's the primary
// library) in the background, each with its backup as before. Edits are
// saved one after another in the order they were made. When the last one
// is saved, the libraries are read again (quietly, so the screen doesn't
// jump); if one fails, the screen is reloaded from the library so it never
// shows a change that wasn't saved.
import { editPlaylists, type PathEdit } from "$lib/api";
import { flash, track } from "$lib/status.svelte";

let queue: Promise<unknown> = Promise.resolve();
let pending = 0;

async function save(sourceId: number, edits: PathEdit[], what: string): Promise<boolean> {
  try {
    const saved = await track("Saving playlists…", editPlaylists(sourceId, edits));
    let text = `${what}: saved in ${saved.saved_in.join(" and ")}`;
    if (saved.copied) text += `; ${saved.copied} file${saved.copied === 1 ? "" : "s"} copied from the stick into your import folder`;
    if (saved.skipped.length) text += `; not in ${saved.skipped.join(", ")}`;
    if (saved.notes.length) text += `. ${saved.notes.join(". ")}`;
    flash(text, saved.notes.length ? 12000 : 8000);
    return true;
  } catch (e) {
    flash(`${what} not saved: ${e}`, 10000);
    // Undo what the screen already shows.
    window.dispatchEvent(new Event("krate:playlists-reload"));
    return false;
  }
}

export function savePlaylistEdits(sourceId: number, edits: PathEdit[], what: string): Promise<boolean> {
  pending += 1;
  const run = queue.then(() => save(sourceId, edits, what));
  queue = run.finally(() => {
    pending -= 1;
    if (pending === 0) {
      window.dispatchEvent(new Event("krate:libraries-changed"));
      // OpenCrate's own playlists aren't read again from an app's files: ask
      // the sidebar for the saved playlists (their song counts) directly.
      window.dispatchEvent(new Event("krate:playlists-reload"));
    }
  });
  return run;
}
