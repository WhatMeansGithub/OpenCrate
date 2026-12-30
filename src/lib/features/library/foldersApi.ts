// IPC wrappers for music folders (the user's own folders, browsed in OpenCrate).
import { invoke } from "@tauri-apps/api/core";

export interface MusicFolder {
  path: string;
  name: string;
  /** False when it isn't there now (e.g. its drive is unplugged). */
  available: boolean;
}

export interface SubFolder {
  path: string;
  name: string;
}

export interface FolderFile {
  path: string;
  name: string;
  /** "MP3 File" etc. */
  kind: string;
  size: number;
  /** Unix time in seconds. */
  modified: number | null;
  /** Only in the cloud: its tags aren't read, as that would download it. */
  online_only: boolean;
  /** The song's id in OpenCrate's own library, if it's there. */
  track_id: number | null;
}

export interface Listing {
  folders: SubFolder[];
  files: FolderFile[];
  /** A search found more than it returns. */
  truncated: boolean;
}

export interface FileTags {
  path: string;
  title: string;
  artist: string;
  album: string;
  genre: string;
  duration_ms: number | null;
}

export const foldersList = () => invoke<MusicFolder[]>("folders_list");
export const foldersAdd = (paths: string[]) => invoke<MusicFolder[]>("folders_add", { paths });
/** Take a folder off the list; nothing on disk changes. */
export const foldersRemove = (path: string) => invoke<MusicFolder[]>("folders_remove", { path });
/** What's in a folder or, with `search`, what matches anywhere inside it. */
export const foldersBrowse = (path: string, search?: string) =>
  invoke<Listing>("folders_browse", { path, search: search || null });
export const foldersTags = (paths: string[]) => invoke<FileTags[]>("folders_tags", { paths });
