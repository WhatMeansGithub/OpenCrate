// The Edit feature: change a track's title, artist, album, genre, ... by
// hand. The right-click menu opens the dialog (shown by `EditHost`).
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import EditHost from "./EditHost.svelte";

const edit: FeatureUI = {
  id: "edit",
  panel: EditHost,
  init: () => {
    addTrackActions({
      label: () => "Edit info…",
      hint: () => "Change the title, artist, album, genre, ... (select several to change them all at once). Written into the audio files, Engine DJ and Rekordbox, with backups",
      run: (trackId, trackIds) =>
        window.dispatchEvent(new CustomEvent("krate:edit-open", { detail: { trackIds: trackIds.length ? trackIds : [trackId] } })),
    });
  },
};
export default edit;
