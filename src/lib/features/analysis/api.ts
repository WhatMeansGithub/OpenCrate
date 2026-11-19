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

/** What this computer can do, to size background analysis. */
export interface AnalysisHardware {
  fast_cores: number;
  logical_cores: number;
  memory_gb: number | null;
  /** What to start with. */
  recommended: number;
  /** The most that makes sense. */
  max: number;
}
export const analysisHardware = () => invoke<AnalysisHardware>("analysis_hardware");

/** Find the key of tracks in OpenCrate's library that have none (tempo and
 * grid stay as they are); returns how many got one. */
export const analysisFindKeys = () => invoke<number>("analysis_find_keys");
export const analysisFindKeysStop = () => invoke<void>("analysis_find_keys_stop");
