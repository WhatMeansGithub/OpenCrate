// Playlist edits made in Krate: saved into the library (and the others if
// it's the primary library), then the libraries are read again.
import { editPlaylists, type PathEdit } from "$lib/api";
import { flash, track } from "$lib/status.svelte";

export async function savePlaylistEdits(sourceId: number, edits: PathEdit[], what: string): Promise<boolean> {
  try {
    const saved = await track("Saving playlists…", editPlaylists(sourceId, edits));
    let text = `${what}: saved in ${saved.saved_in.join(" and ")}`;
    if (saved.skipped.length) text += `; not in ${saved.skipped.join(", ")}`;
    flash(text, 8000);
    window.dispatchEvent(new Event("krate:libraries-changed"));
    return true;
  } catch (e) {
    flash(`${what} not saved: ${e}`, 10000);
    return false;
  }
}
