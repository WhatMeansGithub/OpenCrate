// IPC wrappers for the analysis feature.
import { invoke } from "@tauri-apps/api/core";

/** Analyse these tracks (again): the ones in OpenCrate's own library are queued;
 * returns how many. */
export const analysisStop = () => invoke<void>("analysis_stop");
export const analysisQueue = (trackIds: number[]) => invoke<number>("analysis_queue", { trackIds });

export interface AnalysisSettings {
  /** Analyse tracks by themselves when they're added. */
  auto: boolean;
  /** While automatic analysis is on, wait for the power adapter. */
  pause_on_battery: boolean;
  /** How many songs are analysed at once. */
  workers: number;
}
export const analysisGetSettings = () => invoke<AnalysisSettings>("analysis_get_settings");
export const analysisSetSettings = (settings: AnalysisSettings) => invoke<void>("analysis_set_settings", { settings });
