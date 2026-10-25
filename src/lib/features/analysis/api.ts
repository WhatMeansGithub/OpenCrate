// IPC wrappers for the analysis feature.
import { invoke } from "@tauri-apps/api/core";

/** Analyse these tracks (again): the ones in OpenCrate's own library are queued;
 * returns how many. */
export const analysisStop = () => invoke<void>("analysis_stop");
export const analysisQueue = (trackIds: number[]) => invoke<number>("analysis_queue", { trackIds });
