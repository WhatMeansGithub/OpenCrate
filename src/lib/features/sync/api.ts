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

/** `own`: read OpenCrate's own library instead of `source`. */
export const syncSourcePlaylists = (source: SourceSpec, own: boolean) =>
  invoke<PlaylistOutline[]>("sync_source_playlists", { source, own });

export const engineRunning = () => invoke<boolean>("engine_running");

export const syncPreview = (source: SourceSpec, own: boolean, target: string | null, options: SyncOptions) =>
  invoke<SyncSummary>("sync_preview", { source, own, target, options });

/** OpenCrate's own library into Rekordbox: adds songs and playlists (merge only). */
export const syncRekordboxPreview = (target: string | null, rewrite: boolean) =>
  invoke<SyncSummary>("sync_rekordbox_preview", { target, rewrite });
export const syncRekordboxApply = (target: string | null, rewrite: boolean, expected: SyncSummary) =>
  invoke<SyncResult>("sync_rekordbox_apply", { target, rewrite, expected });

/** Into Traktor's collection.nml. Mirrors `convert::traktor_nml::TraktorOptions`. */
export interface TraktorOptions {
  mode: SyncMode;
  cues: CueSelection;
  overwrite_performance: boolean;
  overwrite_info: boolean;
  playlists: string[][];
}
export const syncTraktorPreview = (source: SourceSpec, own: boolean, target: string | null, options: TraktorOptions) =>
  invoke<SyncSummary>("sync_traktor_preview", { source, own, target, options });
export const syncTraktorApply = (
  source: SourceSpec,
  own: boolean,
  target: string | null,
  options: TraktorOptions,
  expected: SyncSummary,
) => invoke<SyncResult>("sync_traktor_apply", { source, own, target, options, expected });

/** Also pass deleted playlists and folders on to Rekordbox / Engine DJ (mirror). */
export const syncMirrorGet = () => invoke<boolean>("sync_mirror_get");
export const syncMirrorSet = (on: boolean) => invoke<void>("sync_mirror_set", { on });

export const syncApply = (
  source: SourceSpec,
  own: boolean,
  target: string | null,
  options: SyncOptions,
  expected: SyncSummary,
) => invoke<SyncResult>("sync_apply", { source, own, target, options, expected });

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
export const syncPushGet = () => invoke<boolean>("sync_push_get");
export const syncPushSet = (on: boolean) => invoke<void>("sync_push_set", { on });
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
  /** Stick playlists (kept, not chosen) that would lose songs not in the library: path, how many. */
  stick_only_songs: [string, number][];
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
  /** Tracks already on the stick that get the waveform Engine DJ would otherwise make. */
  waveforms: number;
  /** Tracks already on the stick whose info or rating changed on the computer. */
  updated: number;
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
  part: "rekordbox" | "engine" | "waveform";
  done: number;
  total: number;
  file: string;
  playlists: string[];
  copied: boolean;
  /** Audio bytes copied so far in this part. */
  bytes: number;
}

export interface StickOutcome {
  /** The computer's player profile put on the stick, if one was chosen. */
  profile: string | null;
  rekordbox: StickResult | null;
  engine: SyncSummary | null;
}

export const stickDrives = () => invoke<Drive[]>("stick_drives");
/** Eject a stick so it can be unplugged safely. */
export const stickEject = (stick: string) => invoke<void>("stick_eject", { stick });
/** `own`: export OpenCrate's own library instead of `source` (Rekordbox's). */
export const stickExportPreview = (source: SourceSpec, own: boolean, stick: string, playlists: string[], rekordbox: boolean, engine: boolean) =>
  invoke<StickPreview>("stick_export_preview", { source, own, stick, playlists, rekordbox, engine });
/** `engineProfile`: a computer player profile to put on the stick (null: the stick keeps its own). */
/** `removeStickOnly`: let songs that aren't in the library any more leave the stick's playlists (`stick_only_songs`). */
export const stickExportApply = (source: SourceSpec, own: boolean, stick: string, playlists: string[], expected: StickPreview, engineProfile: string | null, removeStickOnly: boolean) =>
  invoke<StickOutcome>("stick_export_apply", { source, own, stick, playlists, expected, engineProfile, removeStickOnly });
/** Engine DJ's player profiles on this computer. */
export const stickEngineProfiles = () => invoke<string[]>("stick_engine_profiles");
export const ownPlaylistOutline = () => invoke<PlaylistOutline[]>("own_playlist_outline");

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

/** One of the stick's libraries in an import. */
export interface ImportLibrary {
  format: StickFormat;
  tracks: number;
}

/** The stick's songs against OpenCrate's library. */
export interface ImportSongs {
  total: number;
  in_opencrate: number;
  /** Not in OpenCrate, but a library on this computer has the file: used where it is. */
  on_computer: number;
  to_copy: number;
  to_copy_bytes: number;
  /** Only the title is alike to a song in OpenCrate: treated as new. */
  maybe_same: number;
}

export interface PlaylistBadge {
  path: string[];
  /** Which of the stick's libraries have it. */
  formats: StickFormat[];
}

/** A song a library of the stick holds more than once. */
export interface DuplicateSong {
  name: string;
  /** The most copies any one library holds. */
  copies: number;
  formats: StickFormat[];
  extra_bytes: number;
}

/** The stick's chosen libraries joined: playlists, which library has each, and the songs. */
export interface ImportOverview {
  outline: PlaylistOutline[];
  badges: PlaylistBadge[];
  libraries: ImportLibrary[];
  songs: ImportSongs;
  duplicates: DuplicateSong[];
}

export const stickImportOverview = (stick: string, formats: StickFormat[]) =>
  invoke<ImportOverview>("stick_import_overview", { stick, formats });

/** What importing stick playlists into a library on this computer would do. */
export const stickImportPreview = (stick: string, formats: StickFormat[], target: number, playlists: string[]) =>
  invoke<ImportPlan>("stick_import_preview", { stick, formats, target, playlists });

/** What keeping the stick's and this computer's cue, grid and info versions did. */
export interface VersionsKept {
  stored: number;
  unchanged: number;
  /** Songs whose empty tempo, key or preview were filled from the library. */
  filled: number;
  /** Songs looked at (matched for certain). */
  songs: number;
  /** Choices that changed because of the defaults. */
  chosen: number;
  uncertain: number;
  uncertain_names: string[];
  unusable: string[];
  skipped: string[];
}

/** After an import into OpenCrate: keep every library's version of the songs' DJ data. */
/** `playlists`: only the songs in them (none: all songs). `replace`: apply the defaults to every matching song, replacing earlier choices (the Update button); else only songs without a choice. */
export const stickImportVersions = (stick: string, formats: StickFormat[], playlists: string[], replace: boolean) =>
  invoke<VersionsKept>("stick_import_versions", { stick, formats, playlists, replace });

// ---- Importing a library on this computer into OpenCrate (by hand) ----

/** What to import into OpenCrate from Rekordbox's and Engine DJ's libraries. */
export interface OwnImportOptions {
  /** Leaf playlist paths ("Folder / Name"); empty = the whole library. */
  playlists: string[];
  /** Fill the empty tempo, key, rating and preview of songs. */
  info: boolean;
  /** Include Rekordbox's own sampler files. */
  sampler: boolean;
}

export interface OwnImportPreview {
  songs: number;
  already: number;
  /** New to OpenCrate: added where their files are (nothing is copied). */
  new: number;
  /** New songs whose file isn't there: left out. */
  missing_files: string[];
  with_cues: number;
  with_grid: number;
  with_info: number;
  /** Rekordbox sampler files in the library. */
  sampler_files: number;
  plan: ImportPlan;
}

export interface OwnImportLibraryPreview {
  name: string;
  preview: OwnImportPreview;
}

export interface OwnImported {
  added: number;
  missing_files: number;
  playlists_created: number;
  playlist_entries: number;
  /** Versions of cues, grids and info kept. */
  versions: number;
  filled: number;
}

export interface OwnImportDone {
  libraries: { name: string; imported: OwnImported }[];
  /** Choices that changed because of the defaults in Settings. */
  chosen: number;
}

export const ownImportPreview = (sources: SourceSpec[], options: OwnImportOptions) =>
  invoke<OwnImportLibraryPreview[]>("own_import_preview", { sources, options });
/** `choose`: songs then use the versions the user's defaults say; `replace`: also songs that already have a choice. */
export const ownImportApply = (sources: SourceSpec[], options: OwnImportOptions, choose: boolean, replace: boolean) =>
  invoke<OwnImportDone>("own_import_apply", { sources, options, choose, replace });

export interface TakeoverLibrary {
  name: string;
  kind: string;
  path: string;
  /** The library's own id, once taken over (Rekordbox's DBID, Engine DJ's uuid). */
  identity: string | null;
  taken_over_at: string | null;
}

export interface TakeoverLibraryDone {
  name: string;
  report: { imported: OwnImported; linked: number; unlinked: string[] };
}

/** The libraries on this computer that can be taken over into OpenCrate, and which were. */
export const takeoverStatus = () => invoke<TakeoverLibrary[]>("takeover_status");
/** Takes every library on this computer over: imports it whole and remembers which song is which. Only reads the libraries. */
export const takeoverApply = () => invoke<TakeoverLibraryDone[]>("takeover_apply");

/** Songs of the playlists to export that OpenCrate hasn't analysed yet. */
export interface PendingAnalysis {
  ids: number[];
  titles: string[];
}
export const stickPendingAnalysis = (playlists: string[]) => invoke<PendingAnalysis>("stick_pending_analysis", { playlists });
/** Ask for these songs to be analysed and wait until they all are. */
export const stickWaitForAnalysis = (ids: number[]) => invoke<void>("stick_wait_for_analysis", { ids });
export const stickWaitGet = () => invoke<boolean>("stick_wait_get");
export const stickWaitSet = (wait: boolean) => invoke<void>("stick_wait_set", { wait });

/** Take changes made in Rekordbox / Engine DJ back into OpenCrate. */
export const syncPullGet = () => invoke<boolean>("sync_pull_get");
export const syncPullSet = (on: boolean) => invoke<void>("sync_pull_set", { on });
export interface DataPulled {
  libraries: string[];
  changes: number;
}
/** Look at what changed in the libraries (ratings, track info, cues, grids, new songs) and take it in. */
export const syncPullData = () => invoke<DataPulled>("sync_pull_data");
