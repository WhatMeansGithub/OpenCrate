// The Edit feature: change a track's title, artist, album, genre, ... by
// hand. The right-click menu opens the dialog (shown by `EditHost`).
import { addTrackActions, setInlineEdit } from "$lib/features/library/actions";
import { trackEditSave, type EditField } from "./api";
import type { FeatureUI } from "$lib/features/types";
import EditHost from "./EditHost.svelte";

const edit: FeatureUI = {
  id: "edit",
  panel: EditHost,
  init: () => {
    // Editing a cell in the track list (click a selected track's title, ...).
    setInlineEdit(async (trackId, field, value) => {
      const r = await trackEditSave([trackId], [{ field: field as EditField, value: value.trim() }]);
      if (r.failed.length) throw new Error(r.failed.join("; "));
      // Rekordbox / Engine DJ libraries that were written are read again, then the lists.
      if (r.changed) window.dispatchEvent(new Event("krate:libraries-changed"));
    });
    addTrackActions({
      label: () => "Edit info…",
      hint: () => "Change the title, artist, album, genre, ... (select several to change them all at once). Written into the audio files, Engine DJ and Rekordbox, with backups",
      run: (trackId, trackIds) =>
        window.dispatchEvent(new CustomEvent("krate:edit-open", { detail: { trackIds: trackIds.length ? trackIds : [trackId] } })),
    });
  },
};
export default edit;
