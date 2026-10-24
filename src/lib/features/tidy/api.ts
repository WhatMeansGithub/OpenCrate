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

/** Does the Rekordbox library Tidy writes into use Cloud Library Sync? */
export const tidyRekordboxCloudSync = (source: SourceSpec) => invoke<boolean>("tidy_rekordbox_cloud_sync", { source });

/** Write the changes waiting for Reload Tag straight into Rekordbox. */
export const pushPendingToRekordbox = (source: SourceSpec) =>
  invoke<EngineOutcome>("push_pending_to_rekordbox", { source });

export const cleanupValues = (source: SourceSpec, field: Field) =>
  invoke<ValueCount[]>("cleanup_values", { source, field });

export const cleanupRename = (source: SourceSpec, field: Field, from: string[], to: string) =>
  invoke<TrackFix[]>("cleanup_rename", { source, field, from, to });

export const healthCheck = (source: SourceSpec) => invoke<HealthReport>("health_check", { source });

/** Write the given (already filtered) changes into files and Engine DJ. */
export const cleanupApply = (source: SourceSpec, fixes: TrackFix[], label: string) =>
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
