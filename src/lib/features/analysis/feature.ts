// The Analysis feature: finds the tempo and beatgrid of tracks in OpenCrate's
// own library, in the background (the work is on the Rust side; this shows
// its progress and lets the lists pick up the results).
import { listen } from "@tauri-apps/api/event";
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import { flash, setBackgroundActivity } from "$lib/status.svelte";
import { analysisQueue } from "./api";

interface Progress {
  done: number;
  total: number;
  title: string;
}

const analysis: FeatureUI = {
  id: "analysis",
  init: () => {
    void listen<Progress>("analysis-progress", (e) => {
      const { done, total, title } = e.payload;
      setBackgroundActivity(`Analysing ${done + 1} of ${total}: ${title}`);
    });
    // New tempos and grids: the track lists read them again.
    void listen("analysis-changed", () => window.dispatchEvent(new Event("krate:tracks-changed")));
    void listen("analysis-finished", () => setBackgroundActivity(""));
    // Tracks are waiting but the module isn't installed: say so once.
    let toldAboutModule = false;
    void listen("analysis-needs-module", () => {
      if (toldAboutModule) return;
      toldAboutModule = true;
      flash("Tracks are waiting to be analysed. Download the Analysis module in Settings → Modules (about 13 MB).", 20000);
    });
    void listen<string>("analysis-problem", (e) => flash(e.payload, 15000));
    addTrackActions({
      label: () => "Analyze",
      hint: () => "Find the tempo and beatgrid (tracks in OpenCrate's own library)",
      run: async (trackId) => {
        try {
          const queued = await analysisQueue([trackId]);
          flash(queued ? "Analysing this track in the background." : "Only tracks in OpenCrate's own library can be analysed so far.", 6000);
        } catch (e) {
          flash(`Couldn't analyse: ${e}`, 8000);
        }
      },
    });
  },
};
export default analysis;
