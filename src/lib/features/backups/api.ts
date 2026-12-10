// IPC wrappers for the backups feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";
import type { ChangeSet, EngineOutcome, SyncSummary } from "$lib/api";

export type BackupTarget =
  | { kind: "engine_dj"; library_dir: string }
  | { kind: "rekordbox_db"; db_path: string }
  | { kind: "traktor_nml"; nml_path: string };

export interface BackupInfo {
  dir: string;
  manifest: {
    target: BackupTarget;
    created_at: number;
    reason: string;
    krate_version: string;
    files: { path: string; size: number; sha256: string }[];
  };
  /** What the operation after the backup did (a SyncSummary for syncs). */
  details: SyncSummary | null;
  /** Byte-for-byte identical to the library's current state (list only). */
  is_current?: boolean;
}

export interface LibraryDiff {
  tracks_added: string[];
  tracks_removed: string[];
  tracks_modified: { title: string; changes: string[] }[];
  playlists_added: string[];
  playlists_removed: string[];
  playlists_changed: { path: string; added: string[]; removed: string[] }[];
}

/** What restoring a backup would revert (changes since the backup). */
export const backupChanges = (dir: string) => invoke<LibraryDiff>("backup_changes", { dir });

export const listBackups = () => invoke<BackupInfo[]>("list_backups");

export interface Restored {
  /** The backup holding the state from just before the restore. */
  safety: BackupInfo;
  /** False if an existing backup already held that state (none written). */
  safety_is_new: boolean;
}

export const restoreBackup = (dir: string) => invoke<Restored>("restore_backup", { dir });

export interface Undone {
  files_restored: number;
  failed: [string, string][];
  engine: EngineOutcome | null;
  rekordbox: EngineOutcome | null;
}

export const listChangeSets = () => invoke<ChangeSet[]>("list_change_sets");

export const undoChangeSet = (dir: string) => invoke<Undone>("undo_change_set", { dir });


/** Result of a delete (library backups or undo records). */
export interface Deleted {
  removed: number;
  freed_bytes: number;
  /** Items that couldn't be removed, with the reason. */
  failed: string[];
}

/** Permanently delete library backups (by their `dir`). Can't be undone. */
export const deleteBackups = (dirs: string[]) => invoke<Deleted>("delete_backups", { dirs });

/** Disk space used by each undo record (Tidy and artwork). */
export const historySizes = () => invoke<{ dir: string; bytes: number }[]>("history_sizes");

/** Permanently delete undo records (Tidy and artwork change sets). */
export const deleteHistory = (dirs: string[]) => invoke<Deleted>("delete_history", { dirs });

/** Just what this tab needs of an artwork change set (undo lives in Tidy → Artwork). */
export interface ArtworkSetInfo {
  dir: string;
  created_at: number;
  label: string;
  entries: unknown[];
  undone_at: number | null;
  stopped: boolean;
}

export const artworkSets = () => invoke<ArtworkSetInfo[]>("art_history");

export function formatBytes(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  return `${Math.round(bytes / 1e3)} KB`;
}

export const backupBytes = (b: BackupInfo) => b.manifest.files.reduce((n, f) => n + f.size, 0);
