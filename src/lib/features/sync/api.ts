// IPC wrappers for the sync feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";
import type { SourceSpec, SyncSummary } from "$lib/api";

export interface PlaylistOutline {
  name: string;
  is_folder: boolean;
  track_count: number;
  children: PlaylistOutline[];
}

export type SyncMode = "merge" | "rewrite";

export type CueSelection = "hot_only" | "memory_only" | "both";

export interface SyncOptions {
  mode: SyncMode;
  cues: CueSelection;
  keep_duplicate_cues: boolean;
  overwrite_performance: boolean;
  lock_beatgrids: boolean;
  /** Playlist paths (folders then name); empty = whole library. */
  playlists: string[][];
}

export interface SyncResult {
  summary: SyncSummary;
  backup_dir: string;
}

export const syncSourcePlaylists = (source: SourceSpec) =>
  invoke<PlaylistOutline[]>("sync_source_playlists", { source });

export const engineRunning = () => invoke<boolean>("engine_running");

export const syncPreview = (source: SourceSpec, target: string | null, options: SyncOptions) =>
  invoke<SyncSummary>("sync_preview", { source, target, options });

export const syncApply = (
  source: SourceSpec,
  target: string | null,
  options: SyncOptions,
  expected: SyncSummary,
) => invoke<SyncResult>("sync_apply", { source, target, options, expected });
