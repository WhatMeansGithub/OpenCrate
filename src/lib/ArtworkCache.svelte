<script lang="ts">
  // Settings → Appearance → Album art: the thumbnail cache's size, and
  // clearing it, either all of it or for chosen playlists and folders.
  import { onMount } from "svelte";
  import { artworkCacheStats, artworkCacheUsage, artworkCacheUsageOf, listPlaylists, listSources, type CacheStats, type PlaylistRow, type Source } from "$lib/api";
  import { clearArtworkCache } from "$lib/artwork.svelte";

  let stats = $state<CacheStats | null>(null);
  let busy = $state(false);
  let message = $state("");
  let choosing = $state(false);
  let libraries = $state<{ source: Source; rows: PlaylistRow[]; bytes: Map<number, number> }[]>([]);
  let ticked = $state<Set<number>>(new Set());
  // What clearing the ticked playlists frees (shared tracks counted once).
  let tickedBytes = $state(0);
  $effect(() => {
    const ids = [...ticked];
    if (ids.length === 0) {
      tickedBytes = 0;
      return;
    }
    artworkCacheUsageOf(ids)
      .then((b) => (tickedBytes = b))
      .catch(() => {});
  });

  async function refresh() {
    stats = await artworkCacheStats().catch(() => null);
  }
  onMount(refresh);

  function size(bytes: number): string {
    if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  async function choose() {
    choosing = true;
    message = "";
    ticked = new Set();
    try {
      const sources = await listSources();
      libraries = await Promise.all(
        sources.map(async (source) => {
          const [rows, usage] = await Promise.all([listPlaylists(source.id), artworkCacheUsage(source.id)]);
          return { source, rows, bytes: new Map(usage) };
        }),
      );
    } catch (e) {
      message = String(e);
    }
  }

  function toggle(id: number, on: boolean) {
    const next = new Set(ticked);
    if (on) next.add(id);
    else next.delete(id);
    ticked = next;
  }

  async function clear(playlists: number[] | null) {
    busy = true;
    message = "";
    try {
      await clearArtworkCache(playlists);
      message = playlists ? "Cleared the album art of the chosen playlists." : "Cleared all cached album art.";
      choosing = false;
      await refresh();
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }

  // Playlists in tree order, with their depth for indenting.
  function tree(rows: PlaylistRow[]): { row: PlaylistRow; depth: number }[] {
    const kids = new Map<number | null, PlaylistRow[]>();
    for (const r of rows) kids.set(r.parent_id, [...(kids.get(r.parent_id) ?? []), r]);
    const out: { row: PlaylistRow; depth: number }[] = [];
    const walk = (parent: number | null, depth: number) => {
      for (const r of (kids.get(parent) ?? []).sort((a, b) => a.position - b.position)) {
        out.push({ row: r, depth });
        walk(r.id, depth + 1);
      }
    };
    walk(null, 0);
    return out;
  }
</script>

<div class="cache">
  <p class="desc first">
    OpenCrate keeps small copies of the covers so the track list shows them right away instead of reading every audio file
    again. {#if stats}Cached now: <b>{stats.files.toLocaleString()}</b> cover{stats.files === 1 ? "" : "s"}, {size(stats.bytes)}.{/if}
  </p>
  <div class="row">
    <button class="reset" disabled={busy || !stats?.files} onclick={() => clear(null)}>Clear all</button>
    <button class="reset" disabled={busy || !stats?.files} onclick={choose}>Choose playlists…</button>
    {#if message}<span class="muted small">{message}</span>{/if}
  </div>

  {#if choosing}
    <div class="picker">
      {#each libraries as lib (lib.source.id)}
        <div class="lib">{lib.source.name}</div>
        {#each tree(lib.rows) as { row, depth } (row.id)}
          <label class="pl" style:padding-left="{8 + depth * 16}px">
            <input type="checkbox" checked={ticked.has(row.id)} onchange={(e) => toggle(row.id, e.currentTarget.checked)} />
            <span class="name" class:folder={row.is_folder}>{row.name}</span>
            {#if !row.is_folder}<span class="muted small">{row.track_count} tracks</span>{/if}
            <span class="bytes" class:none={!lib.bytes.get(row.id)}>
              {lib.bytes.get(row.id) ? size(lib.bytes.get(row.id) ?? 0) : "–"}
            </span>
          </label>
        {:else}
          <p class="muted small pl">No playlists.</p>
        {/each}
      {/each}
    </div>
    <div class="row">
      <button class="reset" disabled={busy || ticked.size === 0} onclick={() => clear([...ticked])}>
        Clear {ticked.size || ""} {ticked.size === 1 ? "playlist" : "playlists"}{#if tickedBytes} ({size(tickedBytes)}){/if}
      </button>
      <button class="link" onclick={() => (choosing = false)}>Cancel</button>
      <span class="muted small">Ticking a folder clears everything inside it.</span>
    </div>
  {/if}
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin: 8px 0;
  }
  .picker {
    max-height: 280px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    padding: 4px 0;
    margin-top: 8px;
  }
  .lib {
    padding: 6px 8px 2px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
  }
  .pl {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 8px;
    cursor: pointer;
  }
  .pl:hover {
    background: var(--hover);
  }
  .folder {
    font-weight: 600;
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bytes {
    margin-left: auto;
    padding-left: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .bytes.none {
    color: var(--muted);
  }
</style>
