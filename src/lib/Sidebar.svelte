<script lang="ts" module>
  import type { PlaylistRow as Row } from "$lib/api";

  interface Node {
    playlist: Row;
    children: Node[];
  }

  // Kept at module level, so open folders survive the sidebar being hidden
  // or the library screen being left and reopened.
  /** Playlist trees per library, with the import they were read from. */
  let trees = $state(new Map<number, { importedAt: number; nodes: Node[] }>());
  /** Open libraries ("s<id>") and folders ("p<id>"). */
  let expanded = $state(new Set<string>());
</script>

<script lang="ts">
  // Imported libraries, each with its playlist tree. Selecting a library
  // shows all its tracks; selecting a playlist shows just that playlist.
  import { listPlaylists, type PlaylistRow, type Source } from "$lib/api";

  interface Props {
    sources: Source[];
    selectedSource: number | null;
    selectedPlaylist: number | null;
    onselect: (sourceId: number, playlistId: number | null) => void;
    onremove: (source: Source) => void;
    /** Hide the sidebar. */
    oncollapse?: () => void;
  }
  let { sources, selectedSource, selectedPlaylist, onselect, onremove, oncollapse }: Props = $props();

  type TreeNode = Node;

  function buildTree(rows: PlaylistRow[]): TreeNode[] {
    const nodes = new Map(rows.map((p) => [p.id, { playlist: p, children: [] as TreeNode[] }]));
    const roots: TreeNode[] = [];
    // Rows arrive ordered by position, so children stay in order.
    for (const node of nodes.values()) {
      const parent = node.playlist.parent_id !== null ? nodes.get(node.playlist.parent_id) : undefined;
      (parent ? parent.children : roots).push(node);
    }
    return roots;
  }

  /** Read a library's playlists (again). */
  async function loadTree(source: Source) {
    const rows = await listPlaylists(source.id);
    trees = new Map(trees).set(source.id, { importedAt: source.imported_at, nodes: buildTree(rows) });
  }

  async function toggle(key: string, source?: Source) {
    const next = new Set(expanded);
    if (next.has(key)) {
      next.delete(key);
    } else {
      next.add(key);
      if (source && !trees.has(source.id)) await loadTree(source);
    }
    expanded = next;
  }

  // Libraries that were re-imported get their playlists read again (open
  // ones right away); removed ones are forgotten.
  $effect(() => {
    for (const [id, tree] of trees) {
      const source = sources.find((s) => s.id === id);
      if (!source) {
        const next = new Map(trees);
        next.delete(id);
        trees = next;
      } else if (source.imported_at !== tree.importedAt) {
        if (expanded.has(`s${id}`)) void loadTree(source);
        else {
          const next = new Map(trees);
          next.delete(id);
          trees = next;
        }
      }
    }
  });

  const kindLabel = { rekordbox_xml: "Rekordbox XML", rekordbox_db: "Rekordbox", engine_dj: "Engine DJ" } as const;
</script>

<nav>
  <div class="head">
    <h2>Libraries</h2>
    {#if oncollapse}
      <button class="collapse" onclick={oncollapse} title="Hide the sidebar" aria-label="Hide the sidebar">‹</button>
    {/if}
  </div>
  {#if sources.length === 0}
    <p class="empty">Nothing imported yet.</p>
  {/if}
  {#each sources as source (source.id)}
    {@const key = `s${source.id}`}
    <div class="source">
      <div class="item" class:selected={selectedSource === source.id && selectedPlaylist === null}>
        <button class="twisty" aria-label="Expand" onclick={() => toggle(key, source)}>
          {expanded.has(key) ? "▾" : "▸"}
        </button>
        <button class="label" onclick={() => onselect(source.id, null)} title={source.path}>
          <span class="name">{source.name}</span>
          <span class="meta">{kindLabel[source.kind]} · {source.track_count.toLocaleString()}</span>
        </button>
        <button class="remove" title="Remove from Krate (your DJ library is not touched)" onclick={() => onremove(source)}>
          ×
        </button>
      </div>
      {#if expanded.has(key)}
        {@render nodes(trees.get(source.id)?.nodes ?? [], source.id, 1)}
      {/if}
    </div>
  {/each}
</nav>

{#snippet nodes(list: TreeNode[], sourceId: number, depth: number)}
  {#each list as node (node.playlist.id)}
    {@const p = node.playlist}
    {@const key = `p${p.id}`}
    <div
      class="item"
      class:selected={selectedPlaylist === p.id}
      style:padding-left="{depth * 14}px"
    >
      {#if p.is_folder}
        <button class="twisty" aria-label="Expand" onclick={() => toggle(key)}>
          {expanded.has(key) ? "▾" : "▸"}
        </button>
        <button class="label folder" onclick={() => toggle(key)}>
          <span class="name">{p.name}</span>
        </button>
      {:else}
        <!-- The song count sits where folders have their arrow. -->
        <span class="twisty count" title="{p.track_count} tracks">{p.track_count}</span>
        <button class="label" onclick={() => onselect(sourceId, p.id)} title={p.name}>
          <span class="name">{p.name}</span>
        </button>
      {/if}
    </div>
    {#if p.is_folder && expanded.has(key)}
      {@render nodes(node.children, sourceId, depth + 1)}
    {/if}
  {/each}
{/snippet}

<style>
  nav {
    overflow-y: auto;
    padding: 8px 0;
    font-size: 13px;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-right: 6px;
  }
  .collapse {
    border: none;
    background: none;
    color: var(--muted);
    font-size: 15px;
    line-height: 1;
    padding: 0 6px 2px;
    border-radius: 4px;
    cursor: pointer;
  }
  .collapse:hover {
    color: var(--text);
    background: var(--hover);
  }
  h2 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 4px 12px 8px;
  }
  .empty {
    color: var(--muted);
    margin: 0 12px;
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
  button {
    background: none;
    border: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    padding: 0;
  }
  .twisty {
    width: 18px;
    flex: none;
    color: var(--muted);
    text-align: center;
  }
  .label {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    padding: 4px 2px;
    text-align: left;
  }
  .item:not(.source > .item) .label {
    flex-direction: row;
  }
  /* Playlist rows: room for a song count in the arrow's slot. */
  .item:not(.source > .item) .twisty {
    width: 30px;
  }
  .twisty.count {
    text-align: right;
    padding-right: 6px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }
  .folder .name {
    color: var(--muted);
  }
  .meta,
  .count {
    font-size: 11px;
    color: var(--muted);
    flex: none;
  }
  .remove {
    visibility: hidden;
    color: var(--muted);
    font-size: 15px;
    padding: 0 4px;
  }
  .item:hover .remove {
    visibility: visible;
  }
</style>
