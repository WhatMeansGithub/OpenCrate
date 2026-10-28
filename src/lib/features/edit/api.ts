// IPC wrappers for the edit feature: changing a track's info by hand.
import { invoke } from "@tauri-apps/api/core";
import type { SourceKind } from "$lib/api";

/** The info of a track (mirrors `krate_core::library::TrackInfo`). */
export interface TrackInfo {
  id: number;
  source_id: number;
  source_kind: SourceKind;
  location: string;
  title: string;
  artist: string;
  album: string;
  genre: string;
  label: string;
  remixer: string;
  comment: string;
  year: number | null;
}

export type EditField = "title" | "artist" | "album" | "genre" | "label" | "remixer" | "comment" | "year";

export interface InfoChange {
  field: EditField;
  value: string;
}

export interface EditSaved {
  changed: number;
  unchanged: number;
  failed: string[];
}

export const trackEditGet = (trackIds: number[]) => invoke<TrackInfo[]>("track_edit_get", { trackIds });
export const trackEditSave = (trackIds: number[], changes: InfoChange[]) => invoke<EditSaved>("track_edit_save", { trackIds, changes });
