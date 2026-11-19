// IPC wrappers for the custom tags feature (the user's own tags on songs).
import { invoke } from "@tauri-apps/api/core";

export interface TagInfo {
  id: number;
  name: string;
  /** How many songs have it. */
  count: number;
}

export interface TrackTags {
  track_id: number;
  tag_ids: number[];
}

export const mytagsList = () => invoke<TagInfo[]>("mytags_list");
/** Returns the existing tag when the name (any case) exists. */
export const mytagsCreate = (name: string) => invoke<TagInfo>("mytags_create", { name });
export const mytagsRename = (id: number, name: string) => invoke<void>("mytags_rename", { id, name });
export const mytagsDelete = (id: number) => invoke<void>("mytags_delete", { id });
export const mytagsForTracks = (trackIds: number[]) => invoke<TrackTags[]>("mytags_for_tracks", { trackIds });
export const mytagsSet = (trackIds: number[], add: number[], remove: number[]) =>
  invoke<void>("mytags_set", { trackIds, add, remove });
