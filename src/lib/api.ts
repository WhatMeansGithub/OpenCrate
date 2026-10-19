// Typed wrappers around Tauri IPC commands.
// Components import from here instead of calling `invoke` directly, so every
// command name and its argument/return types live in one place.
// The interfaces mirror the Rust structs in krate-core (serde field names).
import { invoke } from "@tauri-apps/api/core";

export type SourceKind = "rekordbox_xml" | "rekordbox_db" | "engine_dj";

export interface Source {
  id: number;
  kind: SourceKind;
  path: string;
  name: string;
  imported_at: number;
  track_count: number;
  fingerprint: string | null;
}

export interface PlaylistRow {
  id: number;
  source_id: number;
  parent_id: number | null;
  name: string;
  is_folder: boolean;
  position: number;
  track_count: number;
}

export interface TrackRow {
  id: number;
  source_id: number;
  title: string;
  artist: string;
  album: string;
  genre: string;
  label: string;
  location: string;
  file_kind: string;
  duration_ms: number | null;
  bpm: number | null;
  musical_key: string | null;
  year: number | null;
  rating: number | null;
  bitrate_kbps: number | null;
  date_added: string | null;
  cue_count: number;
  /** Tiny overview waveform (0-255 values), if the DJ app analysed it. */
  waveform: number[] | null;
}

export type SortColumn =
  | "title"
  | "artist"
  | "album"
  | "genre"
  | "bpm"
  | "key"
  | "duration"
  | "year"
  | "rating"
  | "date_added"
  | "position";

export interface TrackQuery {
  source_id: number | null;
  playlist_id: number | null;
  search: string;
  sort: SortColumn;
  descending: boolean;
  offset: number;
  limit: number;
}

export interface TrackPage {
  total: number;
  offset: number;
  rows: TrackRow[];
}

export interface ImportSummary {
  source: Source;
  tracks: number;
  playlists: number;
}

export const coreVersion = () => invoke<string>("core_version");

export const importRekordboxXml = (path: string) =>
  invoke<ImportSummary>("import_rekordbox_xml", { path });

export interface DetectedLibraries {
  rekordbox_db: string | null;
  engine_dj: string | null;
}

export const detectLibraries = () => invoke<DetectedLibraries>("detect_libraries");

/** Omit `path` to import the detected local Rekordbox library. */
export const importRekordboxDb = (path?: string) =>
  invoke<ImportSummary>("import_rekordbox_db", { path: path ?? null });

/** Omit `path` to import the detected Engine Library folder. */
export const importEngineDj = (path?: string) =>
  invoke<ImportSummary>("import_engine_dj", { path: path ?? null });

export const listSources = () => invoke<Source[]>("list_sources");

export const removeSource = (sourceId: number) =>
  invoke<void>("remove_source", { sourceId });

export const listPlaylists = (sourceId: number) =>
  invoke<PlaylistRow[]>("list_playlists", { sourceId });

export const queryTracks = (query: TrackQuery) =>
  invoke<TrackPage>("query_tracks", { query });

// ---- Sync and backups ----

export type SourceSpec =
  | { kind: "rekordbox_db"; path: string | null }
  | { kind: "rekordbox_xml"; path: string }
  | { kind: "engine_dj"; path: string | null };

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

export interface TrackChange {
  title: string;
  cues_added: number;
  loops_added: number;
  beatgrid: "unchanged" | "added" | "replaced";
}

export interface SyncSummary {
  tracks_added: string[];
  tracks_updated: TrackChange[];
  playlists_created: string[];
  playlists_changed: { path: string; added: number; removed: number }[];
  playlists_removed: string[];
  skipped: { title: string; reason: string }[];
  mp3_offsets_estimated: number;
}

export interface SyncResult {
  summary: SyncSummary;
  backup_dir: string;
}

export type BackupTarget =
  | { kind: "engine_dj"; library_dir: string }
  | { kind: "rekordbox_db"; db_path: string };

export interface BackupInfo {
  dir: string;
  manifest: {
    target: BackupTarget;
    created_at: number;
    reason: string;
    krate_version: string;
    files: { path: string; size: number; sha256: string }[];
  };
  /** What the operation after the backup did (a SyncSummary for syncs). */
  details: SyncSummary | null;
  /** Byte-for-byte identical to the library's current state (list only). */
  is_current?: boolean;
}

export interface LibraryDiff {
  tracks_added: string[];
  tracks_removed: string[];
  tracks_modified: { title: string; changes: string[] }[];
  playlists_added: string[];
  playlists_removed: string[];
  playlists_changed: { path: string; added: string[]; removed: string[] }[];
}

/** What restoring a backup would revert (changes since the backup). */
export const backupChanges = (dir: string) => invoke<LibraryDiff>("backup_changes", { dir });

/** Re-import database libraries whose files changed; returns those refreshed. */
export const refreshSources = () => invoke<ImportSummary[]>("refresh_sources");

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

export const listBackups = () => invoke<BackupInfo[]>("list_backups");

export interface Restored {
  /** The backup holding the state from just before the restore. */
  safety: BackupInfo;
  /** False if an existing backup already held that state (none written). */
  safety_is_new: boolean;
}

export const restoreBackup = (dir: string) => invoke<Restored>("restore_backup", { dir });

// ---- DJ apps ----

export type AppId = "rekordbox_db" | "rekordbox_xml" | "engine_dj";

export interface AppInfo {
  id: AppId;
  name: string;
  can_read: boolean;
  can_write: boolean;
  detected: string | null;
  pick: { kind: "file"; extensions: string[] } | { kind: "folder" };
  locate_hint: string;
}

export const djApps = () => invoke<AppInfo[]>("dj_apps");

/** Validate a hand-picked library location; resolves to the path Krate uses. */
export const locateLibrary = (app: AppId, path: string) => invoke<string>("locate_library", { app, path });

// ---- Cleanup and health ----

export type Field = "title" | "artist" | "album" | "genre" | "label" | "remixer" | "comment";

export type Fix =
  | { kind: "fix_casing" }
  | { kind: "replace_with_space"; chars: string[] }
  | { kind: "fix_encoded" }
  | { kind: "extract_artist" }
  | { kind: "extract_remixer" }
  | { kind: "remove_garbage" }
  | { kind: "remove_promo" }
  | { kind: "remove_number_prefix" }
  | { kind: "remove_urls"; whole_comment: boolean }
  | { kind: "add_mix_parentheses" }
  | { kind: "tidy_spacing" };

export interface FieldChange {
  field: Field;
  before: string;
  after: string;
  /** Fix kinds that contributed to this change (empty for renames). */
  by: string[];
}

export interface TrackFix {
  location: string;
  display: string;
  changes: FieldChange[];
}

export interface ValueCount {
  value: string;
  count: number;
}

export type Severity = "error" | "warning" | "info";

export interface HealthIssue {
  kind: string;
  severity: Severity;
  detail: string;
}

export interface HealthReport {
  scanned: number;
  tracks: { location: string; display: string; issues: HealthIssue[] }[];
  counts: Record<string, number>;
}

/** Changes the given fixes would make, applied in combination. */
export const cleanupScan = (source: SourceSpec, fixes: Fix[]) =>
  invoke<TrackFix[]>("cleanup_scan", { source, fixes });

/** A track whose file holds Tidy changes its library doesn't show yet. */
export interface PendingTrack extends TrackFix {
  /** Playlists the track is in ("Folder › Playlist"). */
  playlists: string[];
}

/** Tracks whose files have Tidy changes that `source` doesn't show yet
 * (Rekordbox until "Reload Tag"). Tidy's scans already account for them. */
export const tidyPending = (source: SourceSpec) => invoke<PendingTrack[]>("tidy_pending", { source });

/** Save those tracks as an M3U8 playlist (for Rekordbox's Import Playlist). */
export const exportPendingPlaylist = (source: SourceSpec, dest: string) =>
  invoke<number>("export_pending_playlist", { source, dest });

/** Write the changes waiting for Reload Tag straight into Rekordbox. */
export const pushPendingToRekordbox = (source: SourceSpec) =>
  invoke<EngineOutcome>("push_pending_to_rekordbox", { source });

export const cleanupValues = (source: SourceSpec, field: Field) =>
  invoke<ValueCount[]>("cleanup_values", { source, field });

export const cleanupRename = (source: SourceSpec, field: Field, from: string[], to: string) =>
  invoke<TrackFix[]>("cleanup_rename", { source, field, from, to });

export const healthCheck = (source: SourceSpec) => invoke<HealthReport>("health_check", { source });

// ---- Settings, applying tidy changes, change history ----

export type FileBackupMode = "tags" | "full";

export type Theme = "dark" | "light" | "gray" | "contrast" | "winamp";

export interface Settings {
  file_backup_mode: FileBackupMode;
  theme: Theme;
  /** Write Tidy's changes straight into Rekordbox's database. */
  write_rekordbox_db: boolean;
  /** Keep Engine DJ's library in step with Tidy's changes. */
  write_engine_db: boolean;
  /** Install updates automatically, ask first, or don't check. */
  update_mode: UpdateMode;
  /** An update version the user chose to skip ("" = none). */
  skipped_update: string;
  /** Deck waveform colours. */
  waveform_style: WaveformStyle;
  /** Simple player, one deck, or two decks. */
  player_layout: PlayerLayout;
  /** EQ as knobs or kill buttons. */
  eq_controls: EqControls;
  /** Mixer whose EQ the decks model (`MixerModel.id`). */
  mixer_model: string;
  /** The player at startup. */
  player_start: PlayerStart;
  /** Minimize the player while Sync, Tidy, Backups or Settings is open. */
  player_minimize_elsewhere: boolean;
  /** Whether the player was minimized last (for "remember"). */
  player_minimized: boolean;
  /** Album art in the track list and on decks. */
  show_artwork: boolean;
  /** Track list row height in pixels (18-40). */
  row_height: number;
  /** Audio output device id ("" = the system default). */
  audio_output: string;
  /** Library screen layout as JSON (see layout.svelte.ts); "" = defaults. */
  library_layout: string;
}

export type WaveformStyle = "blue" | "triband" | "rgb";
export type PlayerLayout = "simple" | "single" | "double";
export type EqControls = "knobs" | "buttons";
export type PlayerStart = "maximized" | "minimized" | "remember";

export type UpdateMode = "auto" | "notify" | "off";

export interface ChangeEntry {
  location: string;
  display: string;
  changes: FieldChange[];
  snapshot: { original: string; original_size: number; stored: { mode: FileBackupMode } } | null;
  error: string | null;
  new_size: number | null;
}

export interface EngineOutcome {
  library_dir: string;
  tracks_updated: number;
  backup_dir: string | null;
  error: string | null;
}

export interface ChangeSet {
  dir: string;
  created_at: number;
  mode: FileBackupMode;
  label: string;
  entries: ChangeEntry[];
  engine: EngineOutcome | null;
  /** Rekordbox's database, if Krate wrote the changes into it too. */
  rekordbox: EngineOutcome | null;
  undone_at: number | null;
  /** The user stopped the run before every file was done. */
  stopped: boolean;
}

export interface Undone {
  files_restored: number;
  failed: [string, string][];
  engine: EngineOutcome | null;
  rekordbox: EngineOutcome | null;
}

export const getSettings = () => invoke<Settings>("get_settings");
export const setSettings = (settings: Settings) => invoke<void>("set_settings", { settings });

/** Write the given (already filtered) changes into files and Engine DJ. */
export const cleanupApply = (source: SourceSpec, fixes: TrackFix[], label: string) =>
  invoke<ChangeSet>("cleanup_apply", { source, fixes, label });

/** Stop a running apply after the current file; `undo` also restores the
 * files it already changed. The `cleanupApply` call then resolves. */
export const stopApply = (undo: boolean) => invoke<void>("stop_apply", { undo });

export const listChangeSets = () => invoke<ChangeSet[]>("list_change_sets");
export const undoChangeSet = (dir: string) => invoke<Undone>("undo_change_set", { dir });

/** Changes in a change set that were actually written. */
export const appliedEntries = (set: ChangeSet) => set.entries.filter((e) => e.snapshot && !e.error);

// ---------------------------------------------------------------------------
// USB sticks
// ---------------------------------------------------------------------------

export interface Stick {
  root: string;
  name: string;
  rekordbox: boolean;
  engine: boolean;
}

export type JunkKind = "apple_double" | "ds_store" | "export_lock";

export interface ExportCheck {
  tracks: number;
  playlists: number;
  error: string | null;
  health: HealthReport | null;
}

export interface UsbReport {
  root: string;
  name: string;
  filesystem: string | null;
  filesystem_note: string | null;
  rekordbox: ExportCheck | null;
  rekordbox_has_pdb: boolean;
  engine: ExportCheck | null;
  junk: Partial<Record<JunkKind, { files: number; bytes: number }>>;
}

export interface Removed {
  files: number;
  bytes: number;
  failed: [string, string][];
}

export const usbSticks = () => invoke<Stick[]>("usb_sticks");
/** Read-only check of a stick. Emits `usb-progress` ({stage, done, total}). */
export const usbCheck = (root: string) => invoke<UsbReport>("usb_check", { root });
export const usbRemoveJunk = (root: string, kinds: JunkKind[]) => invoke<Removed>("usb_remove_junk", { root, kinds });

/** Which DJ apps are open right now. */
export interface RunningApps {
  rekordbox: boolean;
  engine: boolean;
}
export const runningApps = () => invoke<RunningApps>("running_apps");

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

export interface Rgb {
  r: number;
  g: number;
  b: number;
}
export interface Cue {
  /** Hot cue slot (0 = A) or null for a memory cue. */
  slot: number | null;
  position_ms: number;
  name: string;
  color: Rgb | null;
}
export interface Loop {
  slot: number | null;
  start_ms: number;
  end_ms: number;
  name: string;
  color: Rgb | null;
}
export interface BeatMarker {
  position_ms: number;
  bpm: number;
  beats_per_bar: number;
  beat_number: number;
}
export interface PlaybackTrack {
  id: number;
  title: string;
  artist: string;
  location: string;
  bpm: number | null;
  musical_key: string | null;
  source_kind: string;
  cues: Cue[];
  loops: Loop[];
  beatgrid: BeatMarker[];
  /** Which parts come from edits made in Krate. */
  edited: { cues: boolean; beatgrid: boolean };
}
export interface DeckLoaded {
  track: PlaybackTrack;
  duration_ms: number;
  /** Peak level per 1/150 s (0-255). */
  detail: number[];
  /** The same for bass, mids and highs, each scaled to its own peak. */
  bands: [number[], number[], number[]];
}
export interface DeckState {
  loaded: boolean;
  playing: boolean;
  position_ms: number;
  duration_ms: number;
  /** Tempo fader (1 = 0 %); follows the master while synced. */
  tempo: number;
  /** Actual playback speed (tempo, nudge, sync corrections). */
  speed: number;
  /** Fractional beat number at the position, if the track has a grid. */
  beat: number | null;
}

export const deckLoad = (deck: number, trackId: number) => invoke<DeckLoaded>("deck_load", { deck, trackId });
export const deckPlay = (deck: number) => invoke<void>("deck_play", { deck });
export const deckPause = (deck: number) => invoke<void>("deck_pause", { deck });
export const deckSeek = (deck: number, positionMs: number) => invoke<void>("deck_seek", { deck, positionMs });
export const deckSetVolume = (deck: number, volume: number) => invoke<void>("deck_set_volume", { deck, volume });
export const deckSetTempo = (deck: number, tempo: number) => invoke<void>("deck_set_tempo", { deck, tempo });
/** Hold a nudge: -1 slower, 1 faster, 0 let go. */
export const deckNudge = (deck: number, direction: number) => invoke<void>("deck_nudge", { deck, direction });
export const deckSetKeylock = (deck: number, on: boolean) => invoke<void>("deck_set_keylock", { deck, on });
export const deckSetKeyShift = (deck: number, semitones: number) =>
  invoke<void>("deck_set_key_shift", { deck, semitones });
export const deckSetSync = (deck: number, on: boolean) => invoke<void>("deck_set_sync", { deck, on });
export const deckSetMaster = (deck: number | null) => invoke<void>("deck_set_master", { deck });
export const deckSetEq = (deck: number, band: number, knob: number) =>
  invoke<void>("deck_set_eq", { deck, band, knob });

/** One EQ band of a mixer model, top (highs) first. */
export interface MixerBand {
  label: string;
  /** Turning fully left silences the band. */
  kill: boolean;
  cut_db: number | null;
  boost_db: number;
}
export interface MixerModel {
  id: string;
  name: string;
  /** Where the figures come from. */
  note: string;
  bands: MixerBand[];
}
/** A track's embedded cover image (empty if none). */
export const trackArtwork = (trackId: number) => invoke<ArrayBuffer>("track_artwork", { trackId });
export interface OutputDevice {
  id: string;
  name: string;
  /** The system's current default output. */
  is_default: boolean;
}
export const audioOutputs = () => invoke<OutputDevice[]>("audio_outputs");
/** Cues / beatgrid edited in Krate for a track's file (null = the DJ
 * library's own). */
export interface TrackEdits {
  cues: Cue[] | null;
  beatgrid: BeatMarker[] | null;
}
export const trackEditsSave = (trackId: number, edits: TrackEdits) =>
  invoke<void>("track_edits_save", { trackId, edits });
export const deckSetGrid = (deck: number, grid: BeatMarker[], durationMs: number) =>
  invoke<void>("deck_set_grid", { deck, grid, durationMs });
export interface AudioStatus {
  running: boolean;
  never_ran: boolean;
  error: string | null;
  uptime_ms: number;
}
/** Is the audio output running? null: the engine hasn't started yet. */
export const audioStatus = () => invoke<AudioStatus | null>("audio_status");
export const mixerModels = () => invoke<MixerModel[]>("mixer_models");
export const decksState = () => invoke<DeckState[]>("decks_state");
export const deckScratchStart = (deck: number) => invoke<void>("deck_scratch_start", { deck });
export const deckScratchMove = (deck: number, positionMs: number) =>
  invoke<void>("deck_scratch_move", { deck, positionMs });
export const deckScratchEnd = (deck: number) => invoke<void>("deck_scratch_end", { deck });

/** True if Krate's database was upgraded by a newer Krate (this one runs
 * on an empty stand-in and must ask for an update). */
export const newerLibrary = () => invoke<boolean>("newer_library");
/** Open the downloads page in the browser. */
export const openDownloads = () => invoke<void>("open_downloads");
/** Open a version's release page on GitHub in the browser. */
export const openRelease = (version: string) => invoke<void>("open_release", { version });
