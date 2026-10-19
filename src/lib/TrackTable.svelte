<script lang="ts">
  // Virtualised track list: only the rows in view (plus a small buffer) are
  // in the DOM, and rows are fetched from Rust in pages as you scroll, so a
  // 50k-track library costs the same as a 50-track one.
  import MiniWave from "$lib/MiniWave.svelte";
  import { thumbs, wantThumbs } from "$lib/artwork.svelte";
  import { TRACK_MIME, decks, loadAuto, loadInto, view } from "$lib/player/playback.svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { rowVars } from "$lib/rows";
  import {
    queryTracks,
    type SortColumn,
    type TrackQuery,
    type TrackRow,
  } from "$lib/api";

  interface Props {
    sourceId: number | null;
    playlistId: number | null;
    search: string;
    /** Bumped when the library was re-imported, to reload rows. */
    revision: number;
  }
  let { sourceId, playlistId, search, revision }: Props = $props();

  // Row height comes from Settings → Appearance → Track list size.
  const ROW_HEIGHT = $derived(view.rowHeight);
  const PAGE_SIZE = 200;
  const OVERSCAN = 10;

  interface Column {
    key: SortColumn;
    label: string;
    width: string;
    cell: (t: TrackRow) => string;
    align?: "right";
  }

  const columns: Column[] = [
    { key: "title", label: "Title", width: "minmax(180px, 3fr)", cell: (t) => t.title },
    { key: "artist", label: "Artist", width: "minmax(140px, 2fr)", cell: (t) => t.artist },
    { key: "album", label: "Album", width: "minmax(100px, 1.5fr)", cell: (t) => t.album },
    { key: "genre", label: "Genre", width: "minmax(80px, 1fr)", cell: (t) => t.genre },
    { key: "bpm", label: "BPM", width: "64px", align: "right", cell: (t) => (t.bpm ? t.bpm.toFixed(1) : "") },
    { key: "key", label: "Key", width: "52px", cell: (t) => t.musical_key ?? "" },
    { key: "duration", label: "Time", width: "60px", align: "right", cell: (t) => formatTime(t.duration_ms) },
    { key: "rating", label: "Rating", width: "92px", cell: (t) => (t.rating ? "★".repeat(t.rating) : "") },
    { key: "year", label: "Year", width: "52px", align: "right", cell: (t) => (t.year ? String(t.year) : "") },
    { key: "date_added", label: "Added", width: "92px", cell: (t) => t.date_added ?? "" },
  ];
  // Album art gets its own narrow column (Settings → Appearance can hide it).
  const gridTemplate = $derived((view.showArtwork ? "34px " : "") + columns.map((c) => c.width).join(" "));

  let sort: SortColumn = $state("title");
  let descending = $state(false);
  let total = $state(0);
  let error = $state("");
  // Fetched pages, keyed by page index. A plain Map inside $state is
  // reactive in Svelte 5 when reassigned, so we replace it on change.
  let pages = $state(new Map<number, TrackRow[]>());
  let selectedId: number | null = $state(null);

  let viewport: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewportHeight = $state(600);

  // Inside a playlist, default to playlist order.
  $effect(() => {
    sort = playlistId !== null ? "position" : "title";
    descending = false;
  });

  // Each distinct query gets a generation number; responses from an older
  // generation (e.g. the user kept typing) are ignored.
  let generation = 0;
  const loading = new Set<number>();

  function baseQuery(): Omit<TrackQuery, "offset" | "limit"> {
    return { source_id: sourceId, playlist_id: playlistId, search, sort, descending };
  }

  // Re-run from scratch whenever the query inputs change.
  $effect(() => {
    void revision;
    const q = baseQuery();
    generation += 1;
    loading.clear();
    pages = new Map();
    total = 0;
    error = "";
    if (viewport) viewport.scrollTop = 0;
    scrollTop = 0;
    void loadPage(0, q, generation);
  });

  async function loadPage(index: number, q: ReturnType<typeof baseQuery>, gen: number) {
    if (loading.has(index)) return;
    loading.add(index);
    try {
      const page = await queryTracks({ ...q, offset: index * PAGE_SIZE, limit: PAGE_SIZE });
      if (gen !== generation) return;
      total = page.total;
      const next = new Map(pages);
      next.set(index, page.rows);
      pages = next;
    } catch (e) {
      if (gen === generation) error = String(e);
    } finally {
      if (gen === generation) loading.delete(index);
    }
  }

  const firstVisible = $derived(Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN));
  const lastVisible = $derived(
    Math.min(total - 1, Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + OVERSCAN),
  );

  // Fetch any pages the visible range needs.
  $effect(() => {
    if (total === 0) return;
    const q = baseQuery();
    const gen = generation;
    for (let p = Math.floor(firstVisible / PAGE_SIZE); p <= Math.floor(lastVisible / PAGE_SIZE); p++) {
      if (!pages.has(p)) void loadPage(p, q, gen);
    }
  });

  const visibleRows = $derived.by(() => {
    const out: { index: number; track: TrackRow | undefined }[] = [];
    for (let i = firstVisible; i <= lastVisible; i++) {
      out.push({ index: i, track: pages.get(Math.floor(i / PAGE_SIZE))?.[i % PAGE_SIZE] });
    }
    return out;
  });

  // Album art for the rows in view, once scrolling pauses.
  $effect(() => {
    if (!view.showArtwork) return;
    const ids = visibleRows.flatMap((r) => (r.track ? [r.track.id] : []));
    const timer = setTimeout(() => wantThumbs(ids), 120);
    return () => clearTimeout(timer);
  });

  function toggleSort(key: SortColumn) {
    if (sort === key) {
      descending = !descending;
    } else {
      sort = key;
      descending = false;
    }
  }

  function formatTime(ms: number | null): string {
    if (!ms) return "";
    const s = Math.round(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  // Right-click menu on a track.
  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function openMenu(x: number, y: number, trackId: number) {
    const deckItem = (deck: number): MenuItem => {
      const name = String.fromCharCode(65 + deck);
      return {
        label: decks[deck].playing ? `Load to Deck ${name} (playing)` : `Load to Deck ${name}`,
        action: () => loadInto(deck, trackId),
        hint: deck === 1 && view.layout !== "double" ? "Switches the player to two decks" : undefined,
      };
    };
    menu = { x, y, items: [deckItem(0), deckItem(1)] };
  }
</script>

<div class="table" class:numbered={playlistId !== null} style:--grid={gridTemplate} style={rowVars(ROW_HEIGHT)}>
  <div class="header row" role="row">
    {#if playlistId !== null}
      <button class="cell num" class:active={sort === "position"} onclick={() => toggleSort("position")}>
        #
      </button>
    {/if}
    {#if view.showArtwork}<span class="cell art-head" aria-label="Album art"></span>{/if}
    {#each columns as col (col.key)}
      <button
        class="cell"
        class:right={col.align === "right"}
        class:active={sort === col.key}
        onclick={() => toggleSort(col.key)}
      >
        {col.label}
        {#if sort === col.key}<span class="arrow">{descending ? "▼" : "▲"}</span>{/if}
      </button>
    {/each}
  </div>

  <div
    class="viewport"
    bind:this={viewport}
    bind:clientHeight={viewportHeight}
    onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
  >
    {#if error}
      <p class="message error">{error}</p>
    {:else if total === 0}
      <p class="message">{search ? "No tracks match your search." : "No tracks here yet."}</p>
    {/if}
    <div class="spacer" style:height="{total * ROW_HEIGHT}px">
      {#each visibleRows as { index, track } (index)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="row"
          class:odd={index % 2 === 1}
          class:selected={track && track.id === selectedId}
          style:transform="translateY({index * ROW_HEIGHT}px)"
          role="row"
          tabindex="-1"
          aria-selected={track !== undefined && track.id === selectedId}
          onclick={() => track && ((selectedId = track.id), (view.selectedTrackId = track.id))}
          ondblclick={() => track && loadAuto(track.id)}
          draggable={track !== undefined}
          ondragstart={(e) => {
            if (!track || !e.dataTransfer) return;
            e.dataTransfer.setData(TRACK_MIME, String(track.id));
            e.dataTransfer.setData("text/plain", `${track.artist} - ${track.title}`);
            e.dataTransfer.effectAllowed = "copy";
          }}
          oncontextmenu={(e) => {
            if (!track) return;
            e.preventDefault();
            selectedId = track.id;
            view.selectedTrackId = track.id;
            openMenu(e.clientX, e.clientY, track.id);
          }}
          title={track?.location}
        >
          {#if playlistId !== null}
            <span class="cell num">{index + 1}</span>
          {/if}
          {#if track && view.showArtwork}
            <span class="cell artcell">
              <span class="art">
                {#if thumbs.get(track.id)}<img src={thumbs.get(track.id)} alt="" draggable="false" />{/if}
              </span>
            </span>
          {/if}
          {#if track}
            {#each columns as col (col.key)}
              {#if col.key === "title"}
                <!-- The waveform sits faintly behind the title. -->
                <span class="cell titled">
                  {#if track.waveform}<MiniWave values={track.waveform} />{/if}
                  <span class="label">{col.cell(track)}</span>
                </span>
              {:else}
                <span class="cell" class:right={col.align === "right"}>{col.cell(track)}</span>
              {/if}
            {/each}
          {/if}
        </div>
      {/each}
    </div>
  </div>
  <footer>{total.toLocaleString()} tracks</footer>
  {#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
</div>

<style>
  .table {
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1;
    font-size: 13px;
  }
  .row {
    display: grid;
    grid-template-columns: var(--grid);
    height: var(--row-h);
    font-size: var(--row-font);
    align-items: center;
  }
  .header.row {
    height: 28px;
    font-size: 13px;
  }
  .numbered .row {
    grid-template-columns: 44px var(--grid);
  }
  .header {
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .header .cell {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
    height: 100%;
  }
  .header .cell.active {
    color: var(--text);
  }
  .arrow {
    font-size: 9px;
    margin-left: 4px;
  }
  .cell {
    padding: 0 8px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .titled {
    position: relative;
  }
  .titled .label {
    position: relative;
  }
  /* Album art: an empty square for tracks without a cover. */
  .artcell {
    display: flex;
    align-items: center;
    padding: 0 0 0 10px;
  }
  .art {
    position: relative;
    display: block;
    width: var(--row-art);
    height: var(--row-art);
    border-radius: 3px;
    overflow: hidden;
    background: color-mix(in srgb, var(--border) 45%, transparent);
  }
  .art img {
    display: block;
    width: 100%;
    height: 100%;
  }
  .right {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .num {
    color: var(--muted);
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .viewport {
    flex: 1;
    overflow-y: auto;
    position: relative;
  }
  .spacer {
    position: relative;
  }
  .spacer .row {
    position: absolute;
    left: 0;
    right: 0;
    cursor: default;
  }
  .row.odd {
    background: var(--stripe);
  }
  .row.selected {
    background: var(--accent-bg);
  }
  .message {
    position: absolute;
    inset: 40px 0 auto;
    text-align: center;
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
  footer {
    flex: none;
    padding: 4px 10px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: 12px;
    background: var(--panel);
  }
</style>
