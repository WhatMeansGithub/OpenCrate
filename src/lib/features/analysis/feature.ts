// The Analysis feature: finds the tempo and beatgrid of tracks in OpenCrate's
// own library, in the background (the work is on the Rust side; this shows
// its progress and lets the lists pick up the results).
import { listen } from "@tauri-apps/api/event";
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import { flash, progressOf, setBackgroundActivity } from "$lib/status.svelte";
import AnalysisSettings from "./AnalysisSettings.svelte";
import SetupAnalysis from "./SetupAnalysis.svelte";
import { analysisQueue, analysisStop } from "./api";

interface Progress {
  done: number;
  total: number;
  title: string;
}

const stop = () => {
  void analysisStop();
  flash("Stopping the analysis after this track. Right-click → Analyze to queue tracks again.", 8000);
};

const analysis: FeatureUI = {
  id: "analysis",
  setupSteps: [{ id: "analysis", title: "Analysis", blurb: "Tempo, beatgrid and key for new songs.", order: 30, component: SetupAnalysis }],
  settingsPages: [{ id: "analysis", name: "Analysis", hint: "Automatic analysis", order: 35, component: AnalysisSettings }],
  init: () => {
    void listen<Progress>("analysis-progress", (e) => {
      const { done, total, title } = e.payload;
      setBackgroundActivity(`Analysing ${done + 1} of ${total}: ${title}`, stop, progressOf(done, total));
    });
    // New tempos and grids: the track lists read them again.
    void listen("analysis-changed", () => window.dispatchEvent(new Event("krate:tracks-changed")));
    void listen("analysis-finished", () => setBackgroundActivity(""));
    void listen<string>("analysis-problem", (e) => flash(e.payload, 15000));
    addTrackActions({
      label: () => "Analyze",
      hint: () => "Find the tempo and beatgrid (tracks in OpenCrate's own library)",
      run: async (trackId, trackIds) => {
        try {
          const queued = await analysisQueue(trackIds.length ? trackIds : [trackId]);
          flash(queued ? `Analysing ${queued === 1 ? "this track" : `${queued} tracks`} in the background.` : "Only tracks in OpenCrate's own library can be analysed so far.", 6000);
        } catch (e) {
          flash(`Couldn't analyse: ${e}`, 8000);
        }
      },
    });
  },
};
export default analysis;
