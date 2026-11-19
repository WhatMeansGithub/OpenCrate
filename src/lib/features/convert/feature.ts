// The Convert feature (always on): convert tracks to another audio format
// with FFmpeg, keeping the originals. The track list's "Convert…" action
// hands the selected tracks to the Convert tab.
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import { flash } from "$lib/status.svelte";
import ConvertTab from "./ConvertTab.svelte";
import { convertSelection } from "./selection.svelte";

const convert: FeatureUI = {
  id: "convert",
  tab: { label: "Convert", order: 35, component: ConvertTab },
  init: () => {
    addTrackActions({
      label: () => "Convert…",
      hint: () => "Convert the selected tracks to another audio format (originals are kept)",
      run: (trackId, trackIds) => {
        convertSelection.ids = trackIds.length ? [...trackIds] : [trackId];
        // init() has no way to switch tabs (only a tab gets ctx.show), so tell the user.
        flash(`${convertSelection.ids.length === 1 ? "1 track" : `${convertSelection.ids.length} tracks`} ready: open the Convert tab.`, 6000);
      },
    });
  },
};
export default convert;
