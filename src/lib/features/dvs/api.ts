// IPC wrappers for the DVS feature (src-tauri/src/features/dvs.rs).
import { invoke } from "@tauri-apps/api/core";

export type DvsMode = "absolute" | "relative" | "internal";

export interface DvsDeckConfig {
  enabled: boolean;
  /** Input channel pair: 0 = 1/2, 1 = 3/4, ... */
  pair: number;
  format: string;
  rpm45: boolean;
  phono: boolean;
  /** 1 = none, up to 32. */
  gain: number;
  swap: boolean;
  mode: DvsMode;
  lead_in_s: number;
}

export interface DvsConfig {
  enabled: boolean;
  /** Input device id ("" = none chosen). */
  device: string;
  /** Input buffer in frames; 0 = the device's own. */
  buffer: number;
  needle_drop: "none" | "cue" | "hot";
  decks: DvsDeckConfig[];
}

export interface DvsSignal {
  mode: DvsMode;
  state: "no_signal" | "position" | "speed_only" | "lead_in" | "internal" | "record_end";
  level_db: number;
  /** Loudest raw input sample lately (1 = full scale). */
  peak: number;
  speed: number;
  record_ms: number | null;
  /** Share of the last second or so with a position, 0..1. */
  quality: number;
  /** Nothing but exact zeros arrives. */
  silent: boolean;
  scope: [number, number][];
}

export interface DvsStatus {
  enabled: boolean;
  starting: boolean;
  error: string | null;
  permission_denied: boolean;
  sample_rate: number;
  channels: number;
  buffer: number | null;
  dropped: number;
  decks: { enabled: boolean; problem: string | null; signal: DvsSignal | null }[];
}

export interface InputDevice {
  id: string;
  name: string;
  is_default: boolean;
  channels: number;
}

export interface TimecodeFormat {
  name: string;
  description: string;
  can_save: boolean;
}

export const dvsConfig = () => invoke<DvsConfig>("dvs_config");
export const dvsSetConfig = (config: DvsConfig) => invoke<void>("dvs_set_config", { config });
export const dvsDevices = () => invoke<InputDevice[]>("dvs_devices");
export const dvsFormats = () => invoke<TimecodeFormat[]>("dvs_formats");
export const dvsStatus = (scope: boolean) => invoke<DvsStatus>("dvs_status", { scope });
export const dvsSetMode = (deck: number, mode: DvsMode) => invoke<void>("dvs_set_mode", { deck, mode });
export const dvsSaveTimecode = (format: string, path: string, minutes: number) =>
  invoke<void>("dvs_save_timecode", { format, path, minutes });
