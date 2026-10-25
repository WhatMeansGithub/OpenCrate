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

/** A category or sort option of a stick's browse menus. */
export interface MenuEntry {
  id: number;
  name: string;
  /** Offered by the player (else in the inactive list). */
  visible: boolean;
  /** Rekordbox won't let it be switched off. */
  locked: boolean;
}
export interface ColorName {
  id: number;
  name: string;
}
export interface Menus {
  categories: MenuEntry[];
  sorts: MenuEntry[];
  /** The sort option shown as the default right-hand column, or null. */
  right_column: number | null;
  colors: ColorName[];
}
export const prefsMenusRead = (stick: string) => invoke<Menus>("prefs_menus_read", { stick });
export const prefsMenusWrite = (stick: string, menus: Menus) => invoke<void>("prefs_menus_write", { stick, menus });

/** One setting of an Engine DJ profile. */
export interface EngineSetting {
  key: string;
  /** Its name in Engine DJ's window. */
  label: string;
  /** The page it is on there ("Playback", "Cues/Loops", ... or "Other"). */
  group: string;
  /** For a toggle: the names of off and on. */
  off_on: [string, string] | null;
  kind: "number" | "toggle" | "choice" | "text" | "color";
  /** A number, true / false, or text (colours as `#aarrggbb`). */
  value: number | boolean | string;
  /** For a choice: what it can be changed to; empty when OpenCrate doesn't know them. */
  choices: string[];
  /** Engine DJ shows it as a slider (a number, or the steps of `choices`). */
  slider: boolean;
}
export interface EngineView {
  settings: EngineSetting[];
  /** Engine DJ's named profiles on this computer. */
  computer_profiles: string[];
  /** The colours of Engine DJ's colour wheel, as `#aarrggbb`. */
  palette: string[];
  /** For a stick: the computer profile whose settings it holds now. */
  matching_profile: string | null;
}
export interface EngineChange {
  key: string;
  value: number | boolean | string;
}
/** Whose profile: a stick's, or a named one of Engine DJ's on this computer. */
export type EngineTarget = { kind: "Stick"; path: string } | { kind: "Profile"; name: string };
export const prefsEngineProfiles = () => invoke<string[]>("prefs_engine_profiles");
export const prefsEngineRead = (target: EngineTarget) => invoke<EngineView>("prefs_engine_read", { target });
export const prefsEngineWrite = (target: EngineTarget, changes: EngineChange[]) =>
  invoke<void>("prefs_engine_write", { target, changes });
export const prefsEngineUse = (stick: string, profile: string) =>
  invoke<void>("prefs_engine_use", { stick, profile });
export const prefsEngineSaveAs = (stick: string, name: string) =>
  invoke<void>("prefs_engine_save_as", { stick, name });
