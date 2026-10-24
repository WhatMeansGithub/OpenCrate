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

// ---- Cue / grid edits made in Krate → Engine DJ ----

/** One file's edits made in Krate (only what the list needs). */
export interface EditedFile {
  location: string;
  title: string;
  artist: string;
  /** UTC, "YYYY-MM-DD HH:MM:SS". */
  updated_at: string;
  edits: { cues: { slot: number | null }[] | null; loops?: unknown[] | null; beatgrid: unknown[] | null };
}

/** What saving a track's edits into Engine DJ changes. */
export interface EditedTrack {
  title: string;
  location: string;
  hot_cues_before: number;
  hot_cues_after: number;
  beatgrid: "unchanged" | "added" | "replaced";
  /** Rekordbox only (Engine has no memory cues). */
  memory_cues_before: number;
  memory_cues_after: number;
  /** Hot loops replaced by a hot cue in the same slot (Rekordbox). */
  loops_replaced: number;
  /** Saved loops before / after (0 / 0 when the loops weren't edited). */
  loops_before: number;
  loops_after: number;
}
export interface EditsSummary {
  /** Tracks Engine has differently (the rest are up to date). */
  tracks: EditedTrack[];
  not_in_library: string[];
  not_analysed: string[];
  memory_cues_skipped: number;
  mp3_offsets_estimated: number;
  /** Rekordbox: files whose grid edit isn't saved yet (a later step). */
  grids_not_saved: string[];
  /** Rekordbox: cues saved in the nearest Rekordbox colour (no exact match). */
  colors_approximated: number;
  /** Rekordbox: the library uses Cloud Library Sync. */
  cloud_sync: boolean;
  /** Engine: loops left out because all 8 loop slots were taken. */
  loops_not_saved: number;
}
export interface EditsPreview {
  library: string;
  summary: EditsSummary;
}
export interface EditsResult {
  summary: EditsSummary;
  backup_dir: string;
}

export const editsList = () => invoke<EditedFile[]>("edits_list");
/** Compare every edited track with a DJ library (path null = this computer's). Read-only. */
export const editsPreview = (targetApp: AppId, target: string | null) =>
  invoke<EditsPreview>("edits_preview", { targetApp, target });
/** Save the selected tracks' edits (backed up first; the DJ app must be closed). */
export const editsApply = (targetApp: AppId, target: string | null, selected: string[], expected: EditsSummary) =>
  invoke<EditsResult>("edits_apply", { targetApp, target, selected, expected });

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

/** The primary library (source id): its edits made in Krate go straight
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
}

export interface ImportPlan {
  playlists: ImportPlaylist[];
  edits: PathEdit[];
}

/** A stick's playlists in one format ("rekordbox" or "engine"). */
export const stickImportPlaylists = (stick: string, format: "rekordbox" | "engine") =>
  invoke<PlaylistOutline[]>("stick_import_playlists", { stick, format });

/** What importing stick playlists into a library on this computer would do. */
export const stickImportPreview = (stick: string, format: "rekordbox" | "engine", target: number, playlists: string[]) =>
  invoke<ImportPlan>("stick_import_preview", { stick, format, target, playlists });
