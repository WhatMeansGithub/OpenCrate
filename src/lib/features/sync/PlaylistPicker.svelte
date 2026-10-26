<script lang="ts">
  // Checkbox tree of playlists. `selected` holds paths (folder names then
  // the item's name); checking a folder selects everything inside it.
  import type { PlaylistOutline } from "$lib/features/sync/api";
  import Self from "./PlaylistPicker.svelte";

  interface Props {
    nodes: PlaylistOutline[];
    selected: string[][];
    parent?: string[];
    /** True when an ancestor folder is checked. */
    inherited?: boolean;
    /** Short labels shown after an item's name, by the item's path (joined with `key`). */
    badges?: Map<string, string[]>;
  }
  let { nodes, selected = $bindable(), parent = [], inherited = false, badges }: Props = $props();

  let open = $state(new Set<string>());
  const key = (p: string[]) => p.join("\u0000");

  function isChecked(path: string[]) {
    return selected.some((s) => key(s) === key(path));
  }

  function toggle(path: string[]) {
    if (isChecked(path)) {
      selected = selected.filter((s) => key(s) !== key(path));
    } else {
      // Drop selections inside this folder: the folder now covers them.
      const prefix = key(path) + "\u0000";
      selected = [...selected.filter((s) => !key(s).startsWith(prefix)), path];
    }
  }

  function toggleOpen(path: string[]) {
    const next = new Set(open);
    const k = key(path);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    open = next;
  }
</script>

<ul>
  {#each nodes as node (node.name)}
    {@const path = [...parent, node.name]}
    {@const checked = inherited || isChecked(path)}
    <li>
      <div class="item">
        {#if node.is_folder}
          <button type="button" class="twisty" onclick={() => toggleOpen(path)}>{open.has(key(path)) ? "▾" : "▸"}</button>
        {:else}
          <span class="twisty"></span>
        {/if}
        <label>
          <input type="checkbox" {checked} disabled={inherited} onchange={() => toggle(path)} />
          <span class:folder={node.is_folder}>{node.name}</span>
          {#each badges?.get(key(path)) ?? [] as b (b)}<span class="badge">{b}</span>{/each}
          {#if !node.is_folder}<span class="count">{node.track_count}</span>{/if}
        </label>
      </div>
      {#if node.is_folder && open.has(key(path))}
        <Self nodes={node.children} bind:selected parent={path} inherited={checked} {badges} />
      {/if}
    </li>
  {/each}
</ul>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding-left: 14px;
  }
  :global(.picker) > ul {
    padding-left: 0;
  }
  .item {
    display: flex;
    align-items: center;
  }
  .twisty {
    width: 16px;
    flex: none;
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
    padding: 0;
    font: inherit;
  }
  label {
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 2px 0;
    cursor: pointer;
    min-width: 0;
    flex: 1;
  }
  label span:not(.count):not(.badge) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    flex: none;
    font-size: 10px;
    padding: 0 5px;
    border-radius: 8px;
    background: var(--panel-2, rgba(128, 128, 128, 0.2));
    color: var(--muted);
  }
  .folder {
    color: var(--muted);
  }
  .count {
    margin-left: auto;
    color: var(--muted);
    font-size: 11px;
    padding-right: 4px;
  }
</style>
