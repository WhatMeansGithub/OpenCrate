// IPC wrappers for the convert feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Format = "flac" | "wav" | "aiff" | "alac" | "aac" | "mp3";

export const FORMATS: { id: Format; label: string; lossless: boolean }[] = [
  { id: "flac", label: "FLAC (lossless)", lossless: true },
  { id: "wav", label: "WAV (lossless)", lossless: true },
  { id: "aiff", label: "AIFF (lossless)", lossless: true },
  { id: "alac", label: "ALAC (lossless, .m4a)", lossless: true },
  { id: "aac", label: "AAC (lossy, .m4a)", lossless: false },
  { id: "mp3", label: "MP3 (lossy)", lossless: false },
];

export interface ConvertStatus {
  installed: boolean;
  module_id: string;
  rekordbox_found: boolean;
  engine_found: boolean;
}

export interface ResultRow {
  track_id: number;
  ok: boolean;
  new_path: string | null;
  error: string | null;
  switch_error?: string | null;
}

export interface SwitchSkip {
  path: string;
  reason: string;
}

export interface LibSummary {
  switched: number;
  skipped: SwitchSkip[];
  error: string | null;
  backup_dir: string | null;
}

export interface SwitchSummary {
  id: string;
  created_at: number;
  label: string;
  count: number;
  undone: boolean;
  rekordbox: LibSummary | null;
  engine: LibSummary | null;
  own: LibSummary | null;
}

export interface ConvertRunResult {
  rows: ResultRow[];
  switch: SwitchSummary | null;
  cancelled: boolean;
}

export interface ConvertSettings {
  format: Format;
  switch_libraries: boolean;
  /** Convert songs to the default format as they are added to OpenCrate. */
  auto_convert: boolean;
}

export interface ScanScope {
  source_id: number | null;
  playlist_ids: number[];
}

export interface Candidate {
  track_id: number;
  path: string;
  title: string;
  artist: string;
  source_format: Format | null;
  source_bitrate_kbps: number | null;
  target_bitrate_kbps: number | null;
  size_bytes: number;
}

export interface ScanResult {
  scanned: number;
  candidates: Candidate[];
  already_target_format: number;
  refused: { reason: string; count: number }[];
  missing: number;
  cancelled: boolean;
  total_bytes: number;
}

export interface ScanProgress {
  done: number;
  total: number;
}

export interface ConvertProgress {
  done: number;
  total: number;
  current: string;
}

export const convertStatus = () => invoke<ConvertStatus>("convert_status");
export const convertSettings = () => invoke<ConvertSettings>("convert_settings");
export const convertSettingsSet = (settings: ConvertSettings) => invoke<void>("convert_settings_set", { settings });
/** null format / switchLibraries = use the settings. */
export const convertRun = (trackIds: number[], format: Format | null, switchLibraries: boolean | null) =>
  invoke<ConvertRunResult>("convert_run", { trackIds, format, switchLibraries });
export const convertScan = (scope: ScanScope, format: Format | null) =>
  invoke<ScanResult>("convert_scan", { scope, format });
export const convertCancel = () => invoke<void>("convert_cancel");
export const onScanProgress = (cb: (p: ScanProgress) => void): Promise<UnlistenFn> =>
  listen<ScanProgress>("convert-scan-progress", (e) => cb(e.payload));
export const switchHistory = () => invoke<SwitchSummary[]>("switch_history");
export const switchUndo = (id: string) => invoke<SwitchSummary>("switch_undo", { id });
/** Progress of the conversion that runs when music is added (setting). */
export const onAutoConvertProgress = (cb: (p: ConvertProgress) => void): Promise<UnlistenFn> =>
  listen<ConvertProgress>("convert-auto-progress", (e) => cb(e.payload));
export const onConvertProgress = (cb: (p: ConvertProgress) => void): Promise<UnlistenFn> =>
  listen<ConvertProgress>("convert-progress", (e) => cb(e.payload));
