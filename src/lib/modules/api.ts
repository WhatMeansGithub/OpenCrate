// Downloadable modules (optional parts such as analysis engines or FFmpeg):
// the signed catalogue, installing and removing. See
// src-tauri/src/features/modules.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface InstalledModule {
  id: string;
  name: string;
  version: string;
  installed_at: number;
  size: number;
}

export interface ModuleRow {
  id: string;
  name: string;
  description: string;
  /** The catalogue's version (null: installed but no longer listed). */
  version: string | null;
  /** Download size for this computer (null: not available for it). */
  size: number | null;
  installed: InstalledModule | null;
  /** This OpenCrate is new enough for the listed version. */
  compatible: boolean;
  min_app_version: string | null;
}

export interface ModulesView {
  modules: ModuleRow[];
  /** Why the list couldn't be loaded (installed modules still show). */
  problem: string | null;
}

export const modulesList = () => invoke<ModulesView>("modules_list");
export const moduleInstalled = (id: string) => invoke<InstalledModule | null>("module_installed", { id });
export const moduleInstall = (id: string) => invoke<InstalledModule>("module_install", { id });
export const moduleRemove = (id: string) => invoke<void>("module_remove", { id });

export interface ModuleProgress {
  id: string;
  done: number;
  total: number;
}
export const onModuleProgress = (f: (p: ModuleProgress) => void): Promise<UnlistenFn> =>
  listen<ModuleProgress>("module-progress", (e) => f(e.payload));

export function megabytes(bytes: number): string {
  return bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
