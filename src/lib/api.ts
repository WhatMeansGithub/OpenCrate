// Typed wrappers around Tauri IPC commands.
// Components import from here instead of calling `invoke` directly, so every
// command name and its argument/return types live in one place.
// The interfaces mirror the Rust structs in krate-core (serde field names).
import { invoke } from "@tauri-apps/api/core";

export type SourceKind = "rekordbox_xml" | "traktor_nml" | "rekordbox_db" | "engine_dj" | "rekordbox_usb" | "rekordbox_usb_legacy" | "engine_usb" | "opencrate";

/** A library on a USB stick (read-only, shown while plugged in). */
export const isDevice = (s: { kind: SourceKind }) => s.kind === "rekordbox_usb" || s.kind === "rekordbox_usb_legacy" || s.kind === "engine_usb";
/** Libraries whose playlists OpenCrate can edit (not XML snapshots or sticks). */
export const canEditPlaylists = (s: { kind: SourceKind }) => s.kind === "rekordbox_db" || s.kind === "engine_dj" || s.kind === "opencrate";

/** What adding music to OpenCrate's own library did. */
export interface MusicAdded {
  added: number;
  already_there: number;
  /** Playlists made from picked folders. */
  playlists: string[];
  /** Songs converted to the default format on the way in (setting). */
  converted: number;
  /** New songs the automatic conversion left as they were. */
  convert_skipped: number;
  convert_error: string | null;
  /** Where the songs went besides OpenCrate. */
  pushed: Pushed;
}

/** Add files and folders to OpenCrate's own library (the files are only read). */
/** Remove tracks from OpenCrate's own library; the files stay on disk. */
export const removeOwnTracks = (trackIds: number[]) => invoke<number>("remove_own_tracks", { trackIds });

export const addMusic =(paths: string[], foldersAsPlaylists: boolean, intoPlaylist?: string) =>
  invoke<MusicAdded>("add_music", { paths, foldersAsPlaylists, intoPlaylist: intoPlaylist ?? null });

/** A connected stick and OpenCrate's ids for the libraries on it. */
export interface Device {
  root: string;
  name: string;
  total_bytes: number | null;
  free_bytes: number | null;
  /** The stick's Rekordbox OneLibrary (newer players). */
  rekordbox: number | null;
  /** Its older Rekordbox database (Device Library), listed separately as Rekordbox does. */
  rekordbox_legacy: number | null;
  engine: number | null;
  error: string | null;
  /** Its libraries were read again just now (they changed on the stick). */
  changed: boolean;
}

/** Connected sticks; their libraries are read into OpenCrate when they changed. */
export const devices = () => invoke<Device[]>("devices");
/** Eject a stick so it can be unplugged. */
export const deviceEject = (root: string) => invoke<void>("device_eject", { root });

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
  comment: string;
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
  /** The same in three bands, one after the other (low, mid, high), if known. */
  waveform_bands: number[] | null;
  /** Whose cues and loops the track uses: "RB" (Rekordbox), "EDJ" (Engine DJ) or "OC" (OpenCrate's own). */
  cues_from: string | null;
  /** That library in full, e.g. "TEILE STICK · OneLibrary". */
  cues_label: string | null;
  /** The same for the beatgrid. */
  grid_from: string | null;
  grid_label: string | null;
  /** The user's own tags (names, sorted). */
  tags: string[];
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
  | "format"
  | "bitrate"
  | "label"
  | "comment"
  | "position";

export interface TrackQuery {
  source_id: number | null;
  playlist_id: number | null;
  /** A smart playlist: its matching tracks (playlist_id is ignored). */
  smart_id?: number | null;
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

export const importTraktorNml = (path: string) =>
  invoke<ImportSummary>("import_traktor_nml", { path });

export const importRekordboxXml = (path: string) =>
  invoke<ImportSummary>("import_rekordbox_xml", { path });

export interface DetectedLibraries {
  rekordbox_db: string | null;
  engine_dj: string | null;
  traktor_nml: string | null;
  /** Where the file dialog for a Traktor collection opens. */
  traktor_folder: string | null;
}

export const detectLibraries = () => invoke<DetectedLibraries>("detect_libraries");

/** A library in a DJ app's default location on this computer. */
export interface FoundLibrary {
  app: AppId;
  name: string;
  path: string;
}
/** Libraries on this computer not in OpenCrate yet (and not ignored). */
export const foundLibraries = () => invoke<FoundLibrary[]>("found_libraries");
export const ignoredLibraries = () => invoke<FoundLibrary[]>("ignored_libraries");
/** Don't offer these at startup any more. */
export const ignoreLibraries = (libraries: FoundLibrary[]) => invoke<void>("ignore_libraries", { libraries });
/** Offer this library again at the next startup. */
export const unignoreLibrary = (path: string) => invoke<void>("unignore_library", { path });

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

/** A playlist edit made in OpenCrate, by path ("Folder / Name"). */
export type PathEdit =
  | { kind: "create"; path: string; folder: boolean; after?: string }
  | { kind: "rename"; path: string; name: string }
  | { kind: "delete"; path: string }
  | { kind: "add_tracks"; path: string; locations: string[] }
  | { kind: "remove_tracks"; path: string; locations: string[] }
  | { kind: "move"; path: string; parent: string; after?: string }
  | { kind: "move_tracks"; path: string; locations: string[]; before?: string };

export interface PlaylistsSaved {
  /** Files copied from a USB stick into the import folder. */
  copied: number;
  saved_in: string[];
  skipped: string[];
  /** Parts of the edit another library couldn't take, as full sentences. */
  notes: string[];
}

/** Edit playlists in library `sourceId` (and the others if it's the primary library). */
export const editPlaylists = (sourceId: number, edits: PathEdit[]) =>
  invoke<PlaylistsSaved>("edit_playlists", { sourceId, edits });

/** What changes made in OpenCrate did in the other libraries. */
export interface Pushed {
  saved_in: string[];
  waiting: string[];
  /** Libraries whose own playlist changes were taken into OpenCrate. */
  pulled: string[];
  failed: string[];
  /** Parts of a change a library couldn't take, as full sentences. */
  notes: string[];
}

/** Write what waits for Rekordbox / Engine DJ (their app was open) into the ones that are closed now. */
export const outboxFlush = () => invoke<Pushed>("outbox_flush");

export const playlistPath = (playlistId: number) => invoke<string>("playlist_path", { playlistId });


/** Where saved ratings went (see `features::library::set_ratings`). */
export interface RatingsSaved {
  saved_in: string[];
  waiting_for: string[];
}

/** Save star ratings (location, 0-5) made in library `sourceId` (and, if
 * it's the primary library, into the others too). */
export const setRatings = (sourceId: number, ratings: [string, number][]) =>
  invoke<RatingsSaved>("set_ratings", { sourceId, ratings });

export type SourceSpec =
  | { kind: "rekordbox_db"; path: string | null }
  | { kind: "rekordbox_xml"; path: string }
  | { kind: "traktor_nml"; path: string }
  | { kind: "engine_dj"; path: string | null };

export interface TrackChange {
  title: string;
  cues_added: number;
  loops_added: number;
  beatgrid: "unchanged" | "added" | "replaced";
  /** Cues replaced by the source's changed ones. */
  cues_replaced: boolean;
  tags: boolean;
  rating: boolean;
}

export type SyncGroup = "tags" | "rating" | "cues" | "loops" | "grid";
export type SyncSide = "source" | "target";

/** A track and group changed differently in both libraries. */
export interface SyncConflict {
  location: string;
  title: string;
  group: SyncGroup;
  source: string;
  target: string;
  choice: SyncSide | null;
}

/** What changed where since the last sync (two-way sync memory). */
export interface TwoWayReport {
  source_changes: number;
  /** Two-way: target changes copied back into the source ("Title · rating"). */
  copied_back: string[];
  /** Two-way: playlist changes made in the target, copied into the source. */
  playlists_copied_back: string[];
  /** Two-way: playlists changed in both; the source's version stays. */
  playlists_kept: string[];
  playlist_tracks_not_in_source: number;
  target_changes_kept: number;
  removals_not_passed_on: number;
  settled_by_rule: number;
  conflicts: SyncConflict[];
  probably_moved: { library_track_id: string; location: string; linked_id: number; known_location: string }[];
}

export interface SyncSummary {
  tracks_added: string[];
  tracks_updated: TrackChange[];
  playlists_created: string[];
  playlists_changed: { path: string; added: number; removed: number }[];
  playlists_removed: string[];
  /** Songs taken out of the target's collection (Traktor, on request). */
  tracks_removed: string[];
  skipped: { title: string; reason: string }[];
  mp3_offsets_estimated: number;
  two_way: TwoWayReport;
  /** Tracks already in the target without artwork; the sync adds their file's cover. */
  artwork_missing: number;
  /** Tracks already in Engine DJ without a waveform; the sync adds it and marks them analysed. */
  waveforms_missing: number;
}

/** Re-import database libraries whose files changed; returns those refreshed. */
export const refreshSources = () => invoke<ImportSummary[]>("refresh_sources");

/** The DJ apps OpenCrate reads (and writes), plus OpenCrate's own library as a sync target. */
export type AppId = "rekordbox_db" | "rekordbox_xml" | "engine_dj" | "traktor_nml" | "opencrate";

export interface AppInfo {
  id: AppId;
  name: string;
  can_read: boolean;
  /** The folder the file dialog opens in when locating by hand. */
  browse_from?: string | null;
  can_write: boolean;
  detected: string | null;
  pick: { kind: "file"; extensions: string[] } | { kind: "folder" };
  locate_hint: string;
}

export const djApps = () => invoke<AppInfo[]>("dj_apps");

/** Validate a hand-picked library location; resolves to the path OpenCrate uses. */
export const locateLibrary = (app: AppId, path: string) => invoke<string>("locate_library", { app, path });

export type Field = "title" | "artist" | "album" | "genre" | "label" | "remixer" | "comment" | "year";

export interface FieldChange {
  field: Field;
  before: string;
  after: string;
  /** Fix kinds that contributed to this change (empty for renames). */
  by: string[];
  /** What the file itself says, when that's what the change repairs (e.g. a date "25-08-2017"). */
  file_before?: string;
}

/** A change's old value as shown in previews: the library's, plus the file's when it differs. */
export const beforeText = (c: FieldChange) =>
  c.file_before ? `${c.before || "none"} (file: “${c.file_before}”)` : c.before || "(empty)";

export type FileBackupMode = "tags" | "full";

export type Theme = "system" | "dark" | "light" | "gray" | "contrast" | "winamp";

export type EngineProfileStyle = "own" | "engine";

/** Whose DJ data OpenCrate uses for a song. */
export type VersionPrefer = "rekordbox" | "engine" | "own";

export interface Settings {
  file_backup_mode: FileBackupMode;
  theme: Theme;
  /** Accent colour as #rrggbb; empty = the theme's own. */
  accent: string;
  /** The app icon's id (see appIcons.ts); "default" = the bundled one. */
  app_icon: string;
  /** Write Tidy's changes straight into Rekordbox's database. */
  write_rekordbox_db: boolean;
  /** Keep Engine DJ's library in step with Tidy's changes. */
  write_engine_db: boolean;
  /** Put exactly matched online artwork into files without asking. */
  art_auto_apply: boolean;
  /** The user's Discogs token for artwork lookups (empty = not used). */
  discogs_token: string;
  /** Artwork sources switched off: "local" | "itunes" | "deezer" | "discogs" | "musicbrainz". */
  art_sources_off: string[];
  /** Install updates automatically, ask first, or don't check. */
  update_mode: UpdateMode;
  /** An update version the user chose to skip ("" = none). */
  skipped_update: string;
  /** Deck waveform colours. */
  waveform_style: WaveformStyle;
  /** Track list preview: where it is drawn. */
  list_wave_place: ListWavePlace;
  /** Track list preview: colours. */
  list_wave_style: WaveformStyle;
  /** Track list preview: full or half. */
  list_wave_shape: ListWaveShape;
  /** Where music from a USB stick is copied to ("" = Music/OpenCrate). */
  import_folder: string;
  /** Whose cues and loops a song uses: a library's, or "own" (none imported). */
  versions_cues: VersionPrefer;
  /** Whose beatgrid: a library's, or "own" (OpenCrate analyses; all grids are kept). */
  versions_grid: VersionPrefer;
  /** Whose copy wins when a song has both. */
  versions_place: "stick" | "computer";
  /** What merging duplicate songs keeps. */
  versions_merge: VersionPrefer;
  /** Engine DJ profile editor in OpenCrate's own look or copying Engine DJ's. */
  engine_profile_style: EngineProfileStyle;
  /** Simple player, one deck, two or four decks. */
  player_layout: PlayerLayout;
  /** Performance mode: the player on top of the library, no tab bar. */
  player_performance: boolean;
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
  /** Waveform frame rate cap (fps); 0 = the display's rate. */
  frame_cap: number;
  /** Cap on battery (fps); 0 = same as frame_cap. */
  frame_cap_battery: number;
  /** Analyser BPM range: "auto" or "58-115" | "68-135" | "78-155" | "88-175" | "98-195". */
  bpm_range: string;
  /** Key display: "original" | "sharps" | "flats" | "open" | "camelot". */
  key_notation: string;
  /** Output sample rate in Hz; 0 = the device's own. */
  sample_rate: number;
  /** Output buffer in frames; 0 = the device's own. */
  buffer_size: number;
  /** Output channel pair: 0 = 1/2, 1 = 3/4, ... */
  output_channels: number;
  /** "internal" (OpenCrate mixes) or "external" (each deck on its own outputs). */
  output_mode: string;
  /** Headphone channel pair, null = no headphone output. */
  cue_channels: number | null;
  /** Channel pairs of decks A-D with an external mixer. */
  deck_a_channels: number;
  deck_b_channels: number;
  deck_c_channels: number;
  deck_d_channels: number;
  /** "smooth", "power", "linear" or "cut". */
  crossfader_curve: string;
  /** Channel volume faders: "linear", "gradual" or "fast". */
  fader_curve: string;
  /** Bars in a phrase, for the phrase tracker: "4", "8", "16" or "32". */
  phrase_bars: string;
  /** A loaded track starts at its "cue" or its "start". */
  track_start: string;
  /** Deck sync: "bar" | "beat" | "tempo". */
  sync_mode: string;
  /** Sync button: "toggle" | "shift". */
  sync_button: string;
  /** Snap new cues and loops to the grid: "off" | "1/4" | "1/2" | "1" | "4" beats. */
  quantize: string;
  /** Deck times: "static" or "dynamic". */
  time_format: string;
  /** Seconds of track on the deck waveform (2-60). */
  waveform_zoom: number;
  /** Cues the library shows and syncs: "both" | "hot" | "memory". */
  cue_types: string;
  /** Hold the decks' mix at full scale instead of letting it clip. */
  limiter: boolean;
  /** Show each deck's peak level in dB. */
  meter_db: boolean;
  /** Library screen layout as JSON (see layout.svelte.ts); "" = defaults. */
  library_layout: string;
}

export type WaveformStyle = "blue" | "triband" | "rgb";
/** Track list preview: behind the title or in its own column. */
export type ListWavePlace = "behind" | "column";
/** Track list preview: whole waveform (mirrored) or its top half only. */
export type ListWaveShape = "full" | "half";

export type PlayerLayout = "simple" | "single" | "double" | "quad";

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
  /** Rekordbox's database, if OpenCrate wrote the changes into it too. */
  rekordbox: EngineOutcome | null;
  undone_at: number | null;
  /** The user stopped the run before every file was done. */
  stopped: boolean;
  /** Changes left out because the library changed since the preview. */
  stale?: StaleChange[];
}

export interface StaleChange {
  display: string;
  field: Field;
  previewed: string;
  now: string;
}

export const getSettings = () => invoke<Settings>("get_settings");

/** First start on a fresh install: offer the setup dialog (never on existing installs). */
export const setupNeeded = () => invoke<boolean>("setup_needed");
/** Setup was finished or skipped: don't offer it again. */
export const setupFinish = () => invoke<void>("setup_finish");

/** Passing on, taking back and mirroring deletions are all on (Settings → Sync → Keep everything in step). */
export const librariesInStep = () => invoke<boolean>("libraries_in_step");

export const setSettings = (settings: Settings) => invoke<void>("set_settings", { settings });

/** Which DJ apps are open right now. */
export interface RunningApps {
  rekordbox: boolean;
  engine: boolean;
}

export const runningApps = () => invoke<RunningApps>("running_apps");

/** The computer's battery (has_battery false on desktops). */
export interface Power {
  has_battery: boolean;
  percent: number;
  plugged_in: boolean;
  charging: boolean;
  /** Minutes until empty (on battery) or full (charging), if known. */
  minutes_left: number | null;
  /** Plugged in and full. */
  charged: boolean;
}
export const powerStatus = () => invoke<Power>("power_status");

/** A track's album art thumbnail at `size` px: the first byte is 1 (a
 * cached JPEG follows), 0 (no artwork) or 2 (not cached: the full
 * embedded image follows, to shrink and save with `thumbSave`). */
export const trackThumb = (trackId: number, size: number) => invoke<ArrayBuffer>("track_thumb", { trackId, size });
/** Keep a thumbnail in the cache (empty = the file has no artwork). */
export const thumbSave = (trackId: number, size: number, jpeg: Uint8Array) =>
  invoke<void>("thumb_save", { trackId, size, jpeg: Array.from(jpeg) });
export interface CacheStats {
  files: number;
  bytes: number;
}
export const artworkCacheStats = () => invoke<CacheStats>("artwork_cache_stats");
/** Cached album art per playlist / folder of a library: [playlist id, bytes]. */
export const artworkCacheUsage = (sourceId: number) => invoke<[number, number][]>("artwork_cache_usage", { sourceId });
/** Cached album art of these playlists together (shared tracks once). */
export const artworkCacheUsageOf = (playlists: number[]) => invoke<number>("artwork_cache_usage_of", { playlists });
/** Clear cached album art: all (null) or these playlists' tracks; returns
 * the affected track ids (null = all). */
export const artworkCacheClear = (playlists: number[] | null) =>
  invoke<number[] | null>("artwork_cache_clear", { playlists });


/** True if OpenCrate's database was upgraded by a newer OpenCrate (this one runs
 * on an empty stand-in and must ask for an update). */
export const newerLibrary = () => invoke<boolean>("newer_library");

/** Where OpenCrate keeps its own data (Settings → General). */
export interface DataLocation {
  /** The folder in use now. */
  folder: string;
  standard: string;
  /** A folder the user chose (not the standard one). */
  custom: boolean;
  /** The chosen folder can't be used (e.g. its drive is unplugged). */
  problem: string | null;
}
export const dataLocation = () => invoke<DataLocation>("data_location");
/** Set when the chosen data folder isn't available at startup. */
export const dataProblem = () => invoke<string | null>("data_problem");
/** Copy OpenCrate's data into an empty folder and use it from the next start. */
export const moveData = (folder: string) => invoke<string>("move_data", { folder });
/** The sync service ("Dropbox", ...) whose folder this is in, if any. */
export const syncedService = (folder: string) => invoke<string | null>("synced_service", { folder });
/** Use the standard data folder from the next start. */
export const useStandardDataFolder = () => invoke<void>("use_standard_data_folder");

/** Open the downloads page in the browser. */
export const openDownloads = () => invoke<void>("open_downloads");

/** Open a version's release page on GitHub in the browser. */
export const openRelease = (version: string) => invoke<void>("open_release", { version });

/** Changes in a change set that were actually written. */
export const appliedEntries = (set: ChangeSet) => set.entries.filter((e) => e.snapshot && !e.error);

/** Cue, loop and grid edits from the player, saved into the DJ libraries. */
export interface EditsSaved {
  saved_in: string[];
  waiting_for: string[];
  /** Files whose edits are in their libraries now (no longer "edited"). */
  settled: string[];
}

/** Save the player edits of these tracks into their library (and the others if it's the primary library). */
export const saveTrackEdits = (trackIds: number[]) => invoke<EditsSaved>("save_track_edits", { trackIds });
/** Save player edits that waited for Rekordbox or Engine DJ to close. */
export const savePendingEdits = () => invoke<EditsSaved>("save_pending_edits");
