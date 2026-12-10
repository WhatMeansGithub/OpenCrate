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
  /** Where backups were before, while they can still be moved. */
  previous: Destination | null;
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

/** A service reached without its own app (its rclone remote has the same name). */
export type Service = "dropbox" | "onedrive" | "gdrive" | "pcloud" | "box" | "webdav" | "sftp" | "s3";

export interface ServiceInfo {
  id: Service;
  name: string;
  /** Signed in to in the browser; the others take a form. */
  in_browser: boolean;
  connected: boolean;
  /** Why it can't be used in this copy of OpenCrate. */
  unavailable: string | null;
}

export interface Services {
  /** The rclone module. */
  installed: boolean;
  services: ServiceInfo[];
}

/** What the form for a server of your own sends. */
export type Login =
  | { service: "webdav"; url: string; user: string; password: string; allow_plain: boolean }
  | {
      service: "sftp";
      host: string;
      port: number;
      user: string;
      password: string;
      key_file: string;
      key_passphrase: string;
      folder: string;
    }
  | {
      service: "s3";
      endpoint: string;
      region: string;
      bucket: string;
      access_key: string;
      secret_key: string;
      allow_plain: boolean;
    };

export type Task = "backup" | "restore" | "list" | "connect" | "auto" | "move";

export interface Moved {
  /** Everything from the old place is at the new one. */
  complete: boolean;
  copied: string[];
  already_there: string[];
  failed: { id: string; reason: string }[];
  not_done: string[];
  ended: { kind: "stopped" } | { kind: "full" | "gave_up"; reason: string } | null;
}

export const cloudGet = () => invoke<CloudView>("cloud_get");
export const cloudStartupNote = () => invoke<string | null>("cloud_startup_note");
export const cloudItems = () => invoke<Item[]>("cloud_items");
export const cloudStatus = () => invoke<CloudStatus>("cloud_status");
export const cloudSetAuto = (on: boolean) => invoke<void>("cloud_set_auto", { on });
export const cloudSpace = () => invoke<Space>("cloud_space");
export const cloudSetInclude = (include: Choices) => invoke<void>("cloud_set_include", { include });
export const cloudSetDestination = (destination: Destination | null) => invoke<void>("cloud_set_destination", { destination });
export const cloudBackupNow = () => invoke<{ backup: CloudBackup; skipped: string[]; not_uploaded: number }>("cloud_backup_now");
export const cloudBackups = () => invoke<Listing>("cloud_backups");
/** Restore one part; resolves with what to tell the user. */
export const cloudRestore = (id: string, kind: Kind) => invoke<string>("cloud_restore", { id, kind });
export const cloudCancelRestore = () => invoke<void>("cloud_cancel_restore");
export const cloudDeleteBackup = (id: string) => invoke<void>("cloud_delete_backup", { id });
export const cloudStop = (task: Task) => invoke<void>("cloud_stop", { task });
export const cloudServices = () => invoke<Services>("cloud_services");
/** Sign in to a service in the browser. */
export const cloudConnect = (service: Service) => invoke<void>("cloud_connect", { service });
/** Connect to a server of the user's own; an SFTP server's key fingerprint comes back. */
export const cloudConnectServer = (login: Login) => invoke<string | null>("cloud_connect_server", { login });
export const cloudDisconnect = (service: Service) => invoke<void>("cloud_disconnect", { service });
/** Copy the earlier backups to the chosen place; the old one is only read. */
export const cloudMove = () => invoke<Moved>("cloud_move");
export const cloudMoveDeleteOld = () =>
  invoke<{ deleted: string[]; kept: { id: string; reason: string }[]; stopped: boolean }>("cloud_move_delete_old");
export const cloudMoveForget = () => invoke<void>("cloud_move_forget");
