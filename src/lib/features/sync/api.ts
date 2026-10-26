// IPC wrappers for the sync feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";
import type { AppId, PathEdit, SourceSpec, SyncGroup, SyncSide, SyncSummary } from "$lib/api";

export interface PlaylistOutline {
  name: string;
  is_folder: boolean;
  track_count: number;
  /** The playlist's audio files in bytes (0 if unknown). */
  bytes: number;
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
  /** The user's picks for conflicts in the preview. */
  resolutions: Resolution[];
  /** Also copy the target's changes back into the source. */
  two_way: boolean;
}

export interface Resolution {
  location: string;
  group: SyncGroup;
  keep: SyncSide;
}

export type SyncRule = "ask" | "newest" | "source" | "target" | "combine";
export type SyncRules = Record<SyncGroup, SyncRule>;

export const syncRulesGet = () => invoke<SyncRules>("sync_rules_get");
export const syncRulesSet = (rules: SyncRules) => invoke<void>("sync_rules_set", { rules });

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

// ---- Sync runs (undo a whole sync) ----

export interface SyncRun {
  id: number;
  started_at: number;
  finished_at: number | null;
  status: "running" | "done" | "failed" | "undone";
  summary: SyncSummary | null;
  /** Libraries it backed up and wrote ("Engine DJ", "Rekordbox"). */
  libraries: string[];
  /** Only the newest finished sync can be undone. */
  undoable: boolean;
}

export const syncRunsList = () => invoke<SyncRun[]>("sync_runs_list");
export const syncUndo = (run: number) => invoke<void>("sync_undo", { run });

/** The primary library (source id): its edits made in OpenCrate go straight
 * into the other libraries too. */
export const syncPrimaryGet = () => invoke<number | null>("sync_primary_get");
export const syncPrimarySet = (sourceId: number | null) => invoke<void>("sync_primary_set", { sourceId });

/** Sync automatically from the primary library when its app closes. */
export const syncAutoGet = () => invoke<boolean>("sync_auto_get");
export const syncAutoSet = (on: boolean) => invoke<void>("sync_auto_set", { on });
/** Run automatic sync if it's on and there's something to sync. */
export const syncAuto = () => invoke<{ synced: boolean; message: string } | null>("sync_auto");

// ---- USB stick export (Rekordbox formats) ----

export interface Drive {
  root: string;
  name: string;
  /** Holds a Rekordbox export / an Engine DJ library already. */
  rekordbox: boolean;
  /** Has the newer players' database (OneLibrary) / the older one (Device Library). */
  onelibrary: boolean;
  legacy: boolean;
  engine: boolean;
  total_bytes: number | null;
  free_bytes: number | null;
}

/** What's on a stick now (playlist paths). */
export interface StickContents {
  rekordbox: string[];
  engine: string[];
}

export const stickContents = (stick: string) => invoke<StickContents>("stick_contents", { stick });

export interface StickSummary {
  playlists: string[];
  kept_from_stick: string[];
  dropped_from_stick: string[];
  tracks: number;
  skipped: [string, string][];
}

export interface StickResult {
  summary: StickSummary;
  copied: number;
  kept: number;
  analysis_files: number;
  onelibrary: boolean;
  onelibrary_error: string | null;
  backup_dir: string | null;
}

export interface EnginePreview {
  has_library: boolean;
  playlists: string[];
  tracks: number;
  /** Of those, tracks the stick's Engine DJ library doesn't have yet. */
  new_tracks: number;
  /** Their names ("Artist - Title"). */
  new_names: string[];
}

/** What an export would do, per format (null = not chosen). */
export interface StickPreview {
  rekordbox: StickSummary | null;
  engine: EnginePreview | null;
}

/** One `stick-progress` event: the track just finished. */
export interface StickProgress {
  part: "rekordbox" | "engine";
  done: number;
  total: number;
  file: string;
  playlists: string[];
  copied: boolean;
  /** Audio bytes copied so far in this part. */
  bytes: number;
}

export interface StickOutcome {
  rekordbox: StickResult | null;
  engine: SyncSummary | null;
}

export const stickDrives = () => invoke<Drive[]>("stick_drives");
/** Eject a stick so it can be unplugged safely. */
export const stickEject = (stick: string) => invoke<void>("stick_eject", { stick });
export const stickExportPreview = (source: SourceSpec, stick: string, playlists: string[], rekordbox: boolean, engine: boolean) =>
  invoke<StickPreview>("stick_export_preview", { source, stick, playlists, rekordbox, engine });
export const stickExportApply = (source: SourceSpec, stick: string, playlists: string[], expected: StickPreview) =>
  invoke<StickOutcome>("stick_export_apply", { source, stick, playlists, expected });

/** One stick playlist in an import (mirrors `convert::stick::ImportPlaylist`). */
export interface ImportPlaylist {
  stick_path: string;
  path: string;
  exists: boolean;
  matched: number;
  added: number;
  missing: string[];
  /** Tracks only the stick has that this import copies to the computer. */
  brought: string[];
}

export interface ImportPlan {
  playlists: ImportPlaylist[];
  edits: PathEdit[];
}

/** A stick's libraries: Rekordbox's OneLibrary, its older Device Library, Engine DJ's. */
export type StickFormat = "rekordbox" | "rekordbox_legacy" | "engine";

/** A stick's playlists in one format. */
export const stickImportPlaylists = (stick: string, format: StickFormat) =>
  invoke<PlaylistOutline[]>("stick_import_playlists", { stick, format });

/** What importing stick playlists into a library on this computer would do. */
export const stickImportPreview = (stick: string, format: StickFormat, target: number, playlists: string[]) =>
  invoke<ImportPlan>("stick_import_preview", { stick, format, target, playlists });
