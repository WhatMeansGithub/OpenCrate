// The user's music folders: the list (sidebar and folder view share it) and
// adding / removing one. Removing only takes it off the list.
import { open } from "@tauri-apps/plugin-dialog";
import { flash } from "$lib/status.svelte";
import { foldersAdd, foldersList, foldersRemove, type MusicFolder } from "./foldersApi";

export const folders = $state<{ list: MusicFolder[] }>({ list: [] });

/** File names in the order people expect ("2" before "10"). */
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
export const byName = (a: string, b: string) => collator.compare(a, b);

export async function loadFolders() {
  try {
    folders.list = await foldersList();
  } catch (e) {
    flash(`Couldn't read your folders: ${e}`, 8000);
  }
}

/** Pick folders and add them; returns the first one picked. */
export async function pickFolders(): Promise<string | null> {
  try {
    const picked = await open({ title: "Add music folders", multiple: true, directory: true });
    const paths = picked ? (Array.isArray(picked) ? picked : [picked]) : [];
    if (!paths.length) return null;
    folders.list = await foldersAdd(paths);
    return paths[0];
  } catch (e) {
    flash(`Couldn't add the folder: ${e}`, 8000);
    return null;
  }
}

export async function removeFolder(folder: MusicFolder) {
  try {
    folders.list = await foldersRemove(folder.path);
    flash(`"${folder.name}" is off the list. The folder and its music are still on your disk.`, 6000);
  } catch (e) {
    flash(`Couldn't remove the folder: ${e}`, 8000);
  }
}

/** Is `path` the folder `root`, or inside it? */
export function isInside(path: string, root: string): boolean {
  const base = root.replace(/[\\/]+$/, "");
  return path === root || path === base || path.startsWith(`${base}/`) || path.startsWith(`${base}\\`);
}

/** The added folder that holds `path` (the closest one, if they overlap). */
export function rootOf(path: string): MusicFolder | undefined {
  return folders.list.filter((f) => isInside(path, f.path)).sort((a, b) => b.path.length - a.path.length)[0];
}

/** The folders from the added one down to `path`, for the path at the top. */
export function crumbs(path: string): { name: string; path: string }[] {
  const root = rootOf(path);
  if (!root) return [];
  const out = [{ name: root.name, path: root.path }];
  const base = root.path.replace(/[\\/]+$/, "");
  const sep = root.path.includes("\\") ? "\\" : "/";
  let at = base;
  for (const name of path.slice(base.length).split(/[\\/]/).filter(Boolean)) {
    at = `${at}${sep}${name}`;
    out.push({ name, path: at });
  }
  return out;
}
