// IPC wrappers for the player settings feature.
import { invoke } from "@tauri-apps/api/core";

export interface Choice {
  value: number;
  label: string;
}

export interface SettingView {
  file: string;
  key: string;
  label: string;
  group: string;
  /** The byte now in the file (not one of `choices` if the file holds something unknown). */
  value: number;
  choices: Choice[];
}

export interface RekordboxView {
  /** Settings files the stick doesn't have yet. */
  missing: string[];
  settings: SettingView[];
}

export interface Change {
  file: string;
  key: string;
  value: number;
}

export type Replacement = { from: "Defaults" } | { from: "Stick"; stick: string };

export const prefsRekordboxRead = (stick: string) => invoke<RekordboxView>("prefs_rekordbox_read", { stick });
export const prefsRekordboxWrite = (stick: string, changes: Change[]) =>
  invoke<void>("prefs_rekordbox_write", { stick, changes });
export const prefsRekordboxReplace = (stick: string, replacement: Replacement) =>
  invoke<void>("prefs_rekordbox_replace", { stick, replacement });
