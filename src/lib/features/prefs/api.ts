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
  /** Settings files that aren't there yet. */
  missing: string[];
  settings: SettingView[];
  /** For a stick: the settings that differ from Rekordbox's own on this computer. */
  differs_from_computer: string[] | null;
}

export interface Change {
  file: string;
  key: string;
  value: number;
}

/** Whose My Settings: a stick, or Rekordbox's own on this computer. */
export type Target = { kind: "Stick"; path: string } | { kind: "Computer" };
export type Source = { from: "Defaults" } | { from: "Stick"; path: string } | { from: "Computer" };

export const prefsRekordboxRead = (target: Target) => invoke<RekordboxView>("prefs_rekordbox_read", { target });
export const prefsRekordboxWrite = (target: Target, changes: Change[]) =>
  invoke<void>("prefs_rekordbox_write", { target, changes });
export const prefsRekordboxReplace = (target: Target, source: Source) =>
  invoke<void>("prefs_rekordbox_replace", { target, source });
export const prefsGetSync = () => invoke<boolean>("prefs_get_sync");
export const prefsSetSync = (on: boolean) => invoke<void>("prefs_set_sync", { on });
