// IPC wrappers for the versions feature: which library's cues, grid and
// info a song of OpenCrate's own library uses, and merging duplicate songs.
import { invoke } from "@tauri-apps/api/core";
import type { SourceKind } from "$lib/api";

export type VersionKind = "cues" | "grid" | "info";

/** Where a version comes from: a library (a stick's by its name). */
export interface VersionOrigin {
  kind: SourceKind;
  key: string;
  label: string;
}

/** One way a song's cues, grid or info can be. `origin` null = OpenCrate's own. */
export interface VersionItem {
  origin: VersionOrigin | null;
  label: string;
  summary: string;
  captured_at: string | null;
  chosen: boolean;
}

export interface SongVersions {
  track_id: number;
  title: string;
  artist: string;
  cues: VersionItem[];
  grid: VersionItem[];
  info: VersionItem[];
  /** Edited in OpenCrate's player: those edits apply before any version. */
  edited_cues: boolean;
  edited_grid: boolean;
}

export const versionsSong = (trackId: number) => invoke<SongVersions>("versions_song", { trackId });

/** `discardEdits`: forget the player edits of that kind (needed when the song has some). */
export const versionsChoose = (trackId: number, kind: VersionKind, origin: VersionOrigin | null, discardEdits: boolean) =>
  invoke<void>("versions_choose", { trackId, kind, origin, discardEdits });

export interface DuplicateTrack {
  id: number;
  title: string;
  artist: string;
  location: string;
  file_size_bytes: number | null;
  exists: boolean;
  playlists: number;
}

export interface DuplicateGroup {
  tracks: DuplicateTrack[];
  /** The copy to keep by default. */
  keep: number;
  /** "sure" (the same file) or "likely" (same name, clearly different file: look first). */
  certainty: "unsure" | "likely" | "sure";
}

export interface Merge {
  keep: number;
  remove: number[];
}

export interface MergeReport {
  songs: number;
  removed: number;
  playlists: number;
}

export const versionsDuplicates = () => invoke<DuplicateGroup[]>("versions_duplicates");
export const versionsMerge = (merges: Merge[]) => invoke<MergeReport>("versions_merge", { merges });
