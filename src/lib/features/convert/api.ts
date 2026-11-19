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

export interface PreviewRow {
  track_id: number;
  path: string;
  title: string;
  artist: string;
  source_format: Format | null;
  lossless: boolean;
  source_bitrate_kbps: number | null;
  allowed: boolean;
  reason: string | null;
  target_path: string | null;
  target_bitrate_kbps: number | null;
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
}

export interface ConvertProgress {
  done: number;
  total: number;
  current: string;
}

export const convertStatus = () => invoke<ConvertStatus>("convert_status");
export const convertPreview = (trackIds: number[], format: Format) =>
  invoke<PreviewRow[]>("convert_preview", { trackIds, format });
export const convertRun = (trackIds: number[], format: Format, switchLibraries: boolean) =>
  invoke<ConvertRunResult>("convert_run", { trackIds, format, switchLibraries });
export const switchHistory = () => invoke<SwitchSummary[]>("switch_history");
export const switchUndo = (id: string) => invoke<SwitchSummary>("switch_undo", { id });
export const onConvertProgress = (cb: (p: ConvertProgress) => void): Promise<UnlistenFn> =>
  listen<ConvertProgress>("convert-progress", (e) => cb(e.payload));
