// IPC wrappers for the tidy feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";
import type { ChangeSet, EngineOutcome, Field, FieldChange, SourceSpec } from "$lib/api";

export type Fix =
  | { kind: "fix_casing" }
  | { kind: "replace_with_space"; chars: string[] }
  | { kind: "fix_encoded" }
  | { kind: "extract_artist" }
  | { kind: "remove_label_suffix" }
  | { kind: "extract_remixer" }
  | { kind: "remove_garbage" }
  | { kind: "remove_promo" }
  | { kind: "remove_number_prefix" }
  | { kind: "remove_urls"; whole_comment: boolean }
  | { kind: "add_mix_parentheses" }
  | { kind: "tidy_spacing" }
  | { kind: "repair_dates" };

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

/** `source` null = OpenCrate's own library (every song once). */
/** Changes the given fixes would make, applied in combination. */
export const cleanupScan = (source: SourceSpec | null, fixes: Fix[]) =>
  invoke<TrackFix[]>("cleanup_scan", { source, fixes });

/** A track whose file holds Tidy changes its library doesn't show yet. */
export interface PendingTrack extends TrackFix {
  /** Playlists the track is in ("Folder › Playlist"). */
  playlists: string[];
}

/** Tracks whose files have Tidy changes that `source` doesn't show yet
 * (Rekordbox until "Reload Tag"). Tidy's scans already account for them. */
export const tidyPending = (source: SourceSpec | null) => invoke<PendingTrack[]>("tidy_pending", { source });

/** Save those tracks as an M3U8 playlist (for Rekordbox's Import Playlist). */
export const exportPendingPlaylist = (source: SourceSpec | null, dest: string) =>
  invoke<number>("export_pending_playlist", { source, dest });

/** Does the Rekordbox library Tidy writes into use Cloud Library Sync? */
export const tidyRekordboxCloudSync = (source: SourceSpec | null) => invoke<boolean>("tidy_rekordbox_cloud_sync", { source });

/** Write the changes waiting for Reload Tag straight into Rekordbox. */
export const pushPendingToRekordbox = (source: SourceSpec) =>
  invoke<EngineOutcome>("push_pending_to_rekordbox", { source });

export const cleanupValues = (source: SourceSpec | null, field: Field) =>
  invoke<ValueCount[]>("cleanup_values", { source, field });

export const cleanupRename = (source: SourceSpec | null, field: Field, from: string[], to: string) =>
  invoke<TrackFix[]>("cleanup_rename", { source, field, from, to });

export const healthCheck = (source: SourceSpec | null) => invoke<HealthReport>("health_check", { source });

/** Write the given (already filtered) changes into files and Engine DJ. */
export const cleanupApply = (source: SourceSpec | null, fixes: TrackFix[], label: string) =>
  invoke<ChangeSet>("cleanup_apply", { source, fixes, label });

/** Stop a running apply after the current file; `undo` also restores the
 * files it already changed. The `cleanupApply` call then resolves. */
export const stopApply = (undo: boolean) => invoke<void>("stop_apply", { undo });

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

/** Newer players read OneLibrary, older ones the Device Library. */
export interface RekordboxFormats {
  onelibrary: boolean;
  device_library: boolean;
  differences: FormatDifferences | null;
}

export interface FormatDifferences {
  playlists_only_in_onelibrary: string[];
  playlists_only_in_device_library: string[];
  playlists_different: string[];
  files_only_in_onelibrary: number;
  files_only_in_device_library: number;
}

export interface UsbReport {
  root: string;
  name: string;
  filesystem: string | null;
  filesystem_note: string | null;
  rekordbox: ExportCheck | null;
  rekordbox_formats: RekordboxFormats;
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

// ---- Artwork (Tidy → Artwork) ----

/** A track whose file has no embedded cover. */
export interface ArtGap {
  location: string;
  display: string;
  artist: string;
  title: string;
  album: string;
  /** ISO date the track was added, if known. */
  date_added: string | null;
}

export interface ArtWanted {
  location: string;
  artist: string;
  title: string;
  album: string;
}

export type ArtConfidence = "exact" | "maybe" | "no";

export interface ArtOption {
  source: string;
  artist: string;
  title: string;
  album: string;
  /** A web URL, or (for covers found on this computer) a file path: show `preview ?? image_url`. */
  image_url: string;
  /** Small inline data:image/jpeg for local covers. */
  preview: string | null;
  /** Where a local cover came from, e.g. "cover.jpg in the track's folder". */
  label: string | null;
  low_resolution: boolean;
  confidence: ArtConfidence;
}

export interface ArtMatch {
  location: string;
  /** Best first; empty when nothing matched. */
  options: ArtOption[];
  /** Why the search failed (network), if it did. */
  error: string | null;
}

export interface ArtPick {
  location: string;
  display: string;
  image_url: string;
}

export type ShrinkReason = "too_big" | "cmyk" | "unknown_format" | "png" | "progressive";

export interface ShrinkItem {
  location: string;
  display: string;
  before: string;
  after: string;
  before_bytes: number;
  after_bytes: number;
  /** Shrinking also makes it a baseline JPEG every player can show. */
  fixes_compatibility: boolean;
  reason: ShrinkReason;
  /** Worth doing: ticked by default. */
  recommended: boolean;
}

export interface ArtworkEntry {
  location: string;
  display: string;
  before: string;
  after: string;
  snapshot: unknown | null;
  error: string | null;
}

/** One artwork change (added or shrunk covers) that can be undone. */
export interface ArtworkSet {
  dir: string;
  created_at: number;
  mode: string;
  label: string;
  entries: ArtworkEntry[];
  engine: EngineOutcome | null;
  undone_at: number | null;
  stopped: boolean;
}

export interface ArtUndone {
  files_restored: number;
  failed: [string, string][];
  engine: EngineOutcome | null;
}

/** Tracks without an embedded cover. Emits `art-scan-progress` ({done,total}). */
export const artScan = (source: SourceSpec | null) => invoke<ArtGap[]>("art_scan", { source });

/** Check a Discogs token; resolves to the Discogs user name, rejects with a message. */
export const artTestDiscogsToken = (token: string) => invoke<string>("art_test_discogs_token", { token });

/** Look covers up online, one track at a time. Emits `art-find-progress`
 * ({done,total}) before each track and `art-find-result` (an ArtMatch) after. */
export const artFind = (wanted: ArtWanted[]) => invoke<ArtMatch[]>("art_find", { wanted });

/** Stop a running lookup after the current track; `artFind` then resolves. */
export const artFindStop = () => invoke<void>("art_find_stop");

/** Put the chosen covers into the files and Engine DJ. Emits `apply-progress`. */
export const artApply = (source: SourceSpec | null, picks: ArtPick[], label: string) =>
  invoke<ArtworkSet>("art_apply", { source, picks, label });

export const artShrinkScan = (source: SourceSpec | null) => invoke<ShrinkItem[]>("art_shrink_scan", { source });

export const artShrinkApply = (source: SourceSpec | null, locations: string[]) =>
  invoke<ArtworkSet>("art_shrink_apply", { source, locations });

/** Artwork changes, newest first. */
export const artHistory = () => invoke<ArtworkSet[]>("art_history");

export const artUndo = (source: SourceSpec | null, dir: string) => invoke<ArtUndone>("art_undo", { source, dir });

/** Save the tracks one artwork change set changed as an M3U8 playlist, to
 * select in Rekordbox and "Reload Tag". Returns how many it lists. */
export const artExportPlaylist = (dir: string, dest: string) =>
  invoke<number>("art_export_playlist", { dir, dest });

// ---- Tag lookup (Tidy → Tag lookup) ----

export interface TagGap {
  location: string;
  display: string;
  artist: string;
  title: string;
  album: string;
  year: number | null;
  genre: string;
  label: string;
}

export type TagWanted = TagGap;

export interface TagSuggestion {
  source: string;
  album: string;
  year: number | null;
  label: string;
  genre: string;
  exact: boolean;
}

export interface TagMatch {
  location: string;
  display: string;
  suggestion: TagSuggestion | null;
  changes: FieldChange[];
  /** Only "probably the same song": show the changes but leave them unticked. */
  needs_review: boolean;
  error: string | null;
}

export type TagMode = "fill_empty" | "overwrite";

/** Tracks that can be looked up (and, with `onlyMissing`, lack one of `fields`). */
export const tagsScan = (source: SourceSpec | null, fields: Field[], onlyMissing: boolean) =>
  invoke<TagGap[]>("tags_scan", { source, fields, onlyMissing });

/** Look tags up online. Emits `tags-find-progress` ({done,total}), `tags-find-result`
 * (a TagMatch per finished track, any order) and `tags-find-stats`. Changes nothing. */
export const tagsFind = (wanted: TagWanted[], fields: Field[], mode: TagMode, fresh: boolean) =>
  invoke<TagMatch[]>("tags_find", { wanted, fields, mode, fresh });

/** Stop a running lookup after the current tracks; `tagsFind` then resolves. */
export const tagsFindStop = () => invoke<void>("tags_find_stop");

// ---- Moved files ----

export type MatchConfidence = "certain" | "probable" | "ambiguous";

export interface MovedCandidate {
  path: string;
  size: number;
  duration_ms: number | null;
  same_size: boolean;
  same_name: boolean;
}

export interface MovedMatch {
  track: { id: number; location: string; title: string; artist: string; size: number | null; duration_ms: number | null };
  confidence: MatchConfidence;
  /** One candidate for certain / probable; several (best first) for ambiguous. */
  candidates: MovedCandidate[];
}

export interface MovedScan {
  /** Songs of this computer's libraries whose file isn't where it says. */
  missing: number;
  /** Audio files looked at. */
  searched: number;
  matches: MovedMatch[];
  cancelled: boolean;
}

export interface MovedLibraryOutcome {
  switched: number;
  skipped: { path: string; reason: string }[];
  error: string | null;
  backup_dir: string | null;
}

export interface MovedSwitch {
  /** Id for Undo (the shared switch history). */
  id: string;
  count: number;
  undone: boolean;
  rekordbox: MovedLibraryOutcome | null;
  engine: MovedLibraryOutcome | null;
  own: MovedLibraryOutcome | null;
}

export interface MovedResult {
  switch: MovedSwitch | null;
  /** [old location, why] for moves that weren't made. */
  refused: [string, string][];
}

export interface MovedProgress {
  phase: "folders" | "matching";
  done: number;
  total: number | null;
}

/** Folders worth searching, from where the songs that are there live. */
export const relocateFolders = () => invoke<string[]>("relocate_folders");
export const relocateScan = (folders: string[]) => invoke<MovedScan>("relocate_scan", { folders });
export const relocateCancel = () => invoke<void>("relocate_cancel");
export const relocateApply = (moves: { old_location: string; new_location: string }[]) =>
  invoke<MovedResult>("relocate_apply", { moves });
/** Undo a switch (also used for converted files). */
export const undoSwitch = (id: string) => invoke<MovedSwitch>("switch_undo", { id });

export interface DupFile {
  path: string;
  path_key: string;
  /** Kinds of the libraries that list the file. */
  sources: string[];
  playlists: number;
  cues: number;
  rating: number;
  date_added: string;
  size: number;
  sha256: string;
}

/** Files with identical content; `files[keep]` is the proposed keeper. */
export interface DupGroup {
  sha256: string;
  size: number;
  files: DupFile[];
  keep: number;
}

/** Find byte-identical audio files across the libraries on this computer (reads only). */
export const findDuplicateFiles = () => invoke<DupGroup[]>("find_duplicate_files");
export const stopDuplicateSearch = () => invoke<void>("stop_duplicate_search");

export interface DupRemoval {
  keep_path: string;
  remove_paths: string[];
}

export interface EngineRemoveReport {
  removed: number;
  repointed: number;
  playlists_moved: number;
  playlists_dropped: number;
  ratings_carried: number;
  cues_carried: number;
  grids_carried: number;
  skipped: [string, string][];
  handled: string[];
}

export interface RekordboxRemoveReport {
  playlists_changed: number;
  places_moved: number;
  places_dropped: number;
  ratings_carried: number;
  removed_from_collection: number;
  handled: string[];
  skipped: [string, string][];
  /** Whether extra tracks are taken out of Rekordbox's collection (else only their playlist places move). */
  collection_removal: boolean;
}

export interface LastRemoval {
  when: number;
  trashed: string[];
  engine: boolean;
  rekordbox: boolean;
}

export interface DupRemoveResult {
  engine: EngineRemoveReport | null;
  rekordbox: RekordboxRemoveReport | null;
  entries_removed: number;
  entries_repointed: number;
  playlists: number;
  unused: string[];
  still_listed: string[];
  trashed: string[];
  skipped: [string, string][];
  record_folder: string;
}

/** Remove duplicates from OpenCrate's library and move unused extra files to the Trash. */
export const removeDuplicateFiles = (items: DupRemoval[]) => invoke<DupRemoveResult>("remove_duplicate_files", { items });
/** What Engine DJ would change for these removals (null: no Engine DJ library here). */
export const engineDuplicatesPreview = (items: DupRemoval[]) =>
  invoke<EngineRemoveReport | null>("engine_duplicates_preview", { items });
export const rekordboxDuplicatesPreview = (items: DupRemoval[]) =>
  invoke<RekordboxRemoveReport | null>("rekordbox_duplicates_preview", { items });
export const lastDuplicateRemoval = () => invoke<LastRemoval | null>("last_duplicate_removal");
/** Undo the latest removal; returns the files to put back from the Trash. */
export const undoDuplicateRemoval = () => invoke<string[]>("undo_duplicate_removal");
