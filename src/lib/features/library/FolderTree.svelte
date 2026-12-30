<script lang="ts" module>
  import type { SubFolder } from "./foldersApi";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";

  // Kept at module level, so open folders survive leaving the library screen.
  /** Folders inside a folder, read when it's opened. */
  const inside = new SvelteMap<string, SubFolder[]>();
  const expanded = new SvelteSet<string>();
</script>

<script lang="ts">
  // The sidebar's "Folders": the user's own music folders. Clicking one shows
  // what's in it; a folder can be dragged onto an OpenCrate playlist.
  import { listen } from "@tauri-apps/api/event";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { dragSource } from "$lib/drag.svelte";
  import { flash } from "$lib/status.svelte";
  import { byName, folders, isInside, loadFolders, pickFolders, removeFolder } from "./folders.svelte";
  import { foldersBrowse, type MusicFolder } from "./foldersApi";

  interface Props {
    selected: string | null;
    onselect: (path: string) => void;
    onadd: (paths: string[], foldersAsPlaylists: boolean) => void;
  }
  let { selected, onselect, onadd }: Props = $props();

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);

  // The list, and which of them are there: now, and when a drive comes or goes.
  $effect(() => {
    void loadFolders();
    let unlisten: (() => void) | undefined;
    let gone = false;
    void listen("drives-changed", () => void loadFolders()).then((u) => (gone ? u() : (unlisten = u)));
    return () => {
      gone = true;
      unlisten?.();
    };
  });

  async function toggle(path: string) {
    if (expanded.delete(path)) return;
    try {
      // Read again each time, so new folders show up.
      const found = await foldersBrowse(path);
      inside.set(path, found.folders.sort((a, b) => byName(a.name, b.name)));
      expanded.add(path);
    } catch (e) {
      flash(String(e), 8000);
      void loadFolders();
    }
  }

  async function add() {
    const first = await pickFolders();
    if (first) onselect(first);
  }

  function openMenu(e: MouseEvent, folder: SubFolder, root?: MusicFolder) {
    e.preventDefault();
    const items: MenuItem[] = [
      { label: "Add to OpenCrate", action: () => onadd([folder.path], false), hint: "Everything inside, without making a playlist" },
      { label: "Add to OpenCrate as a playlist", action: () => onadd([folder.path], true), hint: "A playlist named after the folder" },
    ];
    if (root) items.push({ label: "Remove from this list", action: () => void removeFolder(root), hint: "The folder and its music stay on your disk" });
    menu = { x: e.clientX, y: e.clientY, items };
  }
</script>

<div class="head">
  <h2>Folders</h2>
  <button class="add" onclick={add} title="Add a folder with music" aria-label="Add a folder with music">+</button>
</div>
{#if folders.list.length === 0}
  <button class="empty" onclick={add}>Add the folders your music is in, and drag songs from them into playlists.</button>
{/if}
{#each folders.list as f (f.path)}
  {@render row(f, 0, f)}
{/each}

{#snippet row(f: SubFolder, depth: number, root?: MusicFolder)}
  {@const missing = root !== undefined && !root.available}
  <!-- Opened and nothing inside: no arrow. -->
  {@const leaf = inside.get(f.path)?.length === 0}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="item"
    class:selected={selected === f.path}
    class:missing
    style:padding-left="{depth * 14}px"
    title={missing ? `${f.path}\nNot available. Is its drive connected?` : f.path}
    oncontextmenu={(e) => openMenu(e, f, root)}
    use:dragSource={{
      payload: () => (missing ? null : { kind: "files", id: null, paths: [f.path], label: f.name }),
      ignore: ".twisty, .remove",
    }}
  >
    <button class="twisty" class:leaf aria-label="Expand" disabled={missing} onclick={() => toggle(f.path)}>
      {expanded.has(f.path) ? "▾" : "▸"}
    </button>
    <button class="label" disabled={missing} onclick={() => onselect(f.path)}><span class="name">{f.name}</span></button>
    {#if root}
      <button
        class="remove"
        title="Remove from this list (the folder and its music stay on your disk)"
        aria-label="Remove {f.name} from this list"
        onclick={() => void removeFolder(root)}>×</button
      >
    {/if}
  </div>
  {#if expanded.has(f.path) && !missing}
    {#each inside.get(f.path) ?? [] as sub (sub.path)}
      {@render row(sub, depth + 1)}
    {/each}
  {/if}
{/snippet}

{#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}

<style>
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 16px;
    padding-right: 12px;
  }
  h2 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 4px 12px 8px;
  }
  button {
    background: none;
    border: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    padding: 0;
  }
  .add,
  .remove {
    color: var(--muted);
    font-size: 15px;
    line-height: 1;
    padding: 0 4px;
    border-radius: 4px;
  }
  .add:hover,
  .remove:hover {
    color: var(--text);
    background: var(--hover);
  }
  .empty {
    color: var(--muted);
    margin: 0 12px;
    text-align: left;
  }
  .empty:hover {
    color: var(--text);
  }
  .item {
    display: flex;
    align-items: center;
    padding-right: 6px;
    border-radius: 4px;
    margin: 0 6px;
  }
  .item:hover {
    background: var(--hover);
  }
  .item.selected {
    background: var(--accent-bg);
  }
  .item:global(.cursor) {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .missing .name {
    color: var(--muted);
    font-style: italic;
  }
  .twisty {
    width: 18px;
    flex: none;
    color: var(--muted);
    text-align: center;
  }
  .twisty.leaf {
    visibility: hidden;
  }
  .label {
    flex: 1;
    min-width: 0;
    display: flex;
    padding: 4px 2px;
    text-align: left;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .remove {
    visibility: hidden;
  }
  .item:hover .remove {
    visibility: visible;
  }
</style>
