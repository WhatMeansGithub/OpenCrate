// IPC wrappers for smart playlists (saved rules, evaluated live by the backend).
import { invoke } from "@tauri-apps/api/core";

export interface SmartRule {
  field: string;
  op: string;
  value: string;
  value2: string;
}

export interface SmartPlaylist {
  id: number;
  source_id: number;
  name: string;
  match_all: boolean;
  rules: SmartRule[];
  position: number;
  /** Songs matching right now. */
  count: number;
}

export const smartList = (sourceId: number | null) => invoke<SmartPlaylist[]>("smart_list", { sourceId });
export const smartCreate = (sourceId: number, name: string, matchAll: boolean, rules: SmartRule[]) =>
  invoke<SmartPlaylist>("smart_create", { sourceId, name, matchAll, rules });
export const smartUpdate = (id: number, name: string, matchAll: boolean, rules: SmartRule[]) =>
  invoke<SmartPlaylist>("smart_update", { id, name, matchAll, rules });
export const smartDelete = (id: number) => invoke<void>("smart_delete", { id });
/** How many songs the rules match right now (nothing is saved). */
export const smartCount = (sourceId: number, matchAll: boolean, rules: SmartRule[]) =>
  invoke<number>("smart_count", { sourceId, matchAll, rules });

/** The user's own tags, for the "Tag" rule. (Features may not import each
 * other, so this calls the mytags command directly.) */
export const listTagsForRules = () => invoke<{ id: number; name: string; count: number }[]>("mytags_list");

/** Values a text field (genre, artist, album, label) has in a library, most used first. */
export const smartValues = (sourceId: number, field: string) => invoke<string[]>("smart_values", { sourceId, field });
