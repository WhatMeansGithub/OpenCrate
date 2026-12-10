// The Versions feature: every library's cues, grid and info for a song of
// OpenCrate's own library, which one is used, and merging duplicate songs.
// The right-click menu opens its dialogs (shown by `VersionsHost`).
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import SetupVersions from "./SetupVersions.svelte";
import VersionsHost from "./VersionsHost.svelte";

const versions: FeatureUI = {
  id: "versions",
  panel: VersionsHost,
  setupSteps: [{ id: "versions", title: "Cues and beatgrids", blurb: "Whose to use when your apps differ.", order: 25, component: SetupVersions }],
  init: () => {
    addTrackActions(
      {
        label: () => "Cues & grid versions…",
        hint: () => "Choose which library's cues and beatgrid the song(s) use (songs in OpenCrate's own library; select several to choose for all of them)",
        run: (trackId, trackIds) =>
          window.dispatchEvent(
            new CustomEvent("krate:versions-open", { detail: { trackId, trackIds: trackIds.length > 1 ? trackIds : [] } }),
          ),
      },
      {
        label: () => "Merge duplicate songs…",
        hint: () => "Find songs OpenCrate's own library holds more than once and merge them",
        run: () => window.dispatchEvent(new Event("krate:merge-open")),
      },
    );
  },
};
export default versions;
