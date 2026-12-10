// IPC wrappers for the cloud backup feature (mirrors features/cloud.rs and
// krate_core::cloud).
import { invoke } from "@tauri-apps/api/core";

export type Destination = { kind: "folder"; path: string } | { kind: "rclone"; remote: string };

export type Kind = "opencrate" | "rekordbox_db" | "engine_dj" | "rekordbox_analysis" | "traktor" | "music";

export interface Choices {
  opencrate: boolean;
  rekordbox: boolean;
  engine: boolean;
  analysis: boolean;
  traktor: boolean;
  music: boolean;
}

export interface Pending {
  device_name: string;
  /** Unix seconds. */
  created_at: number;
}

export interface CloudView {
  destination: Destination | null;
  /** The folder OpenCrate makes inside the destination. */
  folder_name: string;
  device_id: string;
  device_name: string;
  include: Choices;
  restore_pending: Pending | null;
}

/** Something that can be backed up, as found on this computer. */
export interface Item {
  kind: Kind;
  path: string | null;
  size: number;
  /** How many files (music only). */
  count: number | null;
}

/** Room left where the backups go. */
export interface Space {
  free: number | null;
  /** The service that syncs the chosen folder, if any. */
  service: string | null;
}

export type Mark = "ok" | "waiting" | "uploading" | "not_uploaded";

export interface CloudStatus {
  /** The "Back up automatically" switch. */
  auto: boolean;
  /** A manual backup to this destination has been made, so automatic ones run. */
  auto_ready: boolean;
  music_backed_up: boolean;
  libraries: { source_id: number; mark: Mark; at: number | null; detail: string }[];
  notes: string[];
}

export interface CloudBackup {
  id: string;
  device_id: string;
  device_name: string;
  created_at: number;
  app_version: string;
  parts: { kind: Kind; source: string; size: number }[];
  /** Only after a backup: what the user should know about it. */
  warnings: string[];
}

export interface Listing {
  backups: CloudBackup[];
  unreadable: number;
}

export type Task = "backup" | "restore" | "list" | "connect" | "auto";

export const cloudGet = () => invoke<CloudView>("cloud_get");
export const cloudStartupNote = () => invoke<string | null>("cloud_startup_note");
export const cloudItems = () => invoke<Item[]>("cloud_items");
export const cloudStatus = () => invoke<CloudStatus>("cloud_status");
export const cloudSetAuto = (on: boolean) => invoke<void>("cloud_set_auto", { on });
export const cloudSpace = () => invoke<Space>("cloud_space");
export const cloudSetInclude = (include: Choices) => invoke<void>("cloud_set_include", { include });
export const cloudSetDestination = (destination: Destination) => invoke<void>("cloud_set_destination", { destination });
export const cloudBackupNow = () => invoke<{ backup: CloudBackup; skipped: string[]; not_uploaded: number }>("cloud_backup_now");
export const cloudBackups = () => invoke<Listing>("cloud_backups");
/** Restore one part; resolves with what to tell the user. */
export const cloudRestore = (id: string, kind: Kind) => invoke<string>("cloud_restore", { id, kind });
export const cloudCancelRestore = () => invoke<void>("cloud_cancel_restore");
export const cloudDeleteBackup = (id: string) => invoke<void>("cloud_delete_backup", { id });
export const cloudStop = (task: Task) => invoke<void>("cloud_stop", { task });
export const cloudRcloneStatus = () => invoke<{ installed: boolean; connected: boolean }>("cloud_rclone_status");
export const cloudConnectDropbox = () => invoke<void>("cloud_connect_dropbox");
export const cloudDisconnectDropbox = () => invoke<void>("cloud_disconnect_dropbox");
