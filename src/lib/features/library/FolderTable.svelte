<script lang="ts">
  // What's in one of the user's folders: its folders, then its music files.
  // Drag them onto an OpenCrate playlist, or use "Add to playlist". Only the
  // rows in view are in the DOM, and only their tags are read (sorting by a
  // tag reads the rest), so a big folder on a slow drive opens at once.
  import { untrack } from "svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { listPlaylists, type PlaylistRow } from "$lib/api";
  import { dragSource } from "$lib/drag.svelte";
  import { flash } from "$lib/status.svelte";
  import { ui } from "$lib/ui.svelte";
  import { runPrimaryTrackAction, trackMenu } from "./actions";
  import { byName, crumbs, folders, rootOf } from "./folders.svelte";
  import { foldersBrowse, foldersTags, type FileTags, type FolderFile, type Listing } from "./foldersApi";
  import { savePlaylistEdits } from "./playlistEdits";
  import { rowVars } from "./rows";

  interface Props {
    path: string;
    /** OpenCrate's own library, whose playlists songs can be added to. */
    own: number | null;
    search: string;
    /** Bumped when a library changed: which files are in OpenCrate may have too. */
    revision: number;
    onopen: (path: string) => void;
    /** The folder is off the list. */
    onclose: () => void;
    onadd: (paths: string[], foldersAsPlaylists: boolean, intoPlaylist?: string) => Promise<void>;
  }
  let { path, own, search, revision, onopen, onclose, onadd }: Props = $props();

  interface Row {
    path: string;
    name: string;
    /** Null for a folder. */
    file: FolderFile | null;
  }
  type Column = "name" | "title" | "artist" | "album" | "time" | "format" | "size" | "modified";
  const COLUMNS: { key: Column; label: string; right?: boolean }[] = [
    { key: "name", label: "Name" },
    { key: "title", label: "Title" },
    { key: "artist", label: "Artist" },
    { key: "album", label: "Album" },
    { key: "time", label: "Time", right: true },
    { key: "format", label: "Format" },
    { key: "size", label: "Size", right: true },
    { key: "modified", label: "Modified" },
  ];
  /** Columns that come from the files' tags. */
  const FROM_TAGS: Column[] = ["title", "artist", "album", "time"];
  const OVERSCAN = 10;
  const TAGS_AT_ONCE = 50;

  let listing: Listing | null = $state(null);
  let error = $state("");
  let tags = $state(new Map<string, FileTags>());
  let sort: Column = $state("name");
  let descending = $state(false);
  let selected = $state(new Set<string>());
  /** The row clicked last: where a Shift-click's range starts. */
  let anchor: string | null = null;

  // ---- Reading the folder ----

  let generation = 0;
  let shown = "";
  /** Files whose tags were asked for (or can't be read), so each is read once. */
  let asked = new Set<string>();

  async function read() {
    const mine = ++generation;
    const what = `${path}\n${search}`;
    if (what !== shown) {
      // Another folder or search: start afresh. The same one again (a
      // library changed, the window is back in front) keeps its place.
      shown = what;
      listing = null;
      error = "";
      tags = new Map();
      asked = new Set();
      selected = new Set();
      anchor = null;
      ui.selectedTrackId = null;
      if (viewport) viewport.scrollTop = 0;
      scrollTop = 0;
    }
    try {
      const next = await foldersBrowse(path, search);
      if (mine !== generation) return;
      listing = next;
      error = "";
      const there = new Set([...next.folders, ...next.files].map((x) => x.path));
      if ([...selected].some((p) => !there.has(p))) selected = new Set([...selected].filter((p) => there.has(p)));
    } catch (e) {
      if (mine !== generation) return;
      listing = null;
      error = String(e);
    }
  }
  $effect(() => {
    void [path, search, revision];
    untrack(() => void read());
  });
  // Taken off the list while open.
  $effect(() => {
    void folders.list;
    if (!rootOf(path)) onclose();
  });

  async function readTags(files: FolderFile[], gen = shown) {
    const paths = files.filter((f) => !f.online_only && !asked.has(f.path)).map((f) => f.path);
    for (const p of paths) asked.add(p);
    for (let i = 0; i < paths.length; i += TAGS_AT_ONCE) {
      const got = await foldersTags(paths.slice(i, i + TAGS_AT_ONCE)).catch(() => []);
      if (gen !== shown) return;
      const next = new Map(tags);
      for (const t of got) next.set(t.path, t);
      tags = next;
    }
  }

  // ---- Rows ----

  const date = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
  function size(b: number): string {
    return b >= 1e9 ? `${(b / 1e9).toFixed(2)} GB` : b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.ceil(b / 1e3)} KB`;
  }
  function time(ms: number | null | undefined): string {
    if (!ms) return "";
    const s = Math.round(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }
  const format = (f: FolderFile) => f.kind.replace(/ File$/, "");
  function cell(f: FolderFile, key: Column): string {
    const t = tags.get(f.path);
    switch (key) {
      case "name":
        return f.name;
      case "title":
      case "artist":
      case "album":
        return t?.[key] ?? "";
      case "time":
        return time(t?.duration_ms);
      case "format":
        return format(f);
      case "size":
        return size(f.size);
      case "modified":
        return f.modified === null ? "" : date.format(f.modified * 1000);
    }
  }

  const rows = $derived.by((): Row[] => {
    if (!listing) return [];
    const flip = descending ? -1 : 1;
    const compare = (a: FolderFile, b: FolderFile): number => {
      if (sort === "size") return a.size - b.size;
      if (sort === "modified") return (a.modified ?? 0) - (b.modified ?? 0);
      if (sort === "time") return (tags.get(a.path)?.duration_ms ?? 0) - (tags.get(b.path)?.duration_ms ?? 0);
      const [x, y] = [cell(a, sort), cell(b, sort)];
      // Without that tag: at the end, whichever way it's sorted.
      if (!x || !y) return (x ? -1 : y ? 1 : 0) * flip;
      return byName(x, y);
    };
    const dirs = [...listing.folders].sort((a, b) => byName(a.name, b.name) * (sort === "name" ? flip : 1));
    const files = [...listing.files].sort((a, b) => compare(a, b) * flip || byName(a.name, b.name));
    return [...dirs.map((d) => ({ ...d, file: null })), ...files.map((f) => ({ path: f.path, name: f.name, file: f }))];
  });

  let viewport: HTMLDivElement | undefined = $state();
  let viewportHeight = $state(600);
  let scrollTop = $state(0);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ui.rowHeight) - OVERSCAN));
  const visible = $derived(rows.slice(first, Math.ceil((scrollTop + viewportHeight) / ui.rowHeight) + OVERSCAN));

  // Tags for the rows in view, once scrolling pauses.
  $effect(() => {
    const files = visible.flatMap((r) => (r.file ? [r.file] : []));
    const timer = setTimeout(() => void readTags(files), 80);
    return () => clearTimeout(timer);
  });
  // Sorting by a tag needs all of them.
  $effect(() => {
    if (listing && FROM_TAGS.includes(sort)) {
      const files = listing.files;
      untrack(() => void readTags(files));
    }
  });

  function sortBy(key: Column) {
    if (sort === key) descending = !descending;
    else [sort, descending] = [key, false];
  }

  // ---- Selecting ----

  function select(row: Row) {
    selected = new Set([row.path]);
    anchor = row.path;
    ui.selectedTrackId = row.file?.track_id ?? null;
  }

  function click(e: MouseEvent, row: Row) {
    const from = anchor === null ? -1 : rows.findIndex((r) => r.path === anchor);
    if (e.shiftKey && from >= 0) {
      const to = rows.indexOf(row);
      const range = rows.slice(Math.min(from, to), Math.max(from, to) + 1).map((r) => r.path);
      selected = new Set(e.metaKey || e.ctrlKey ? [...selected, ...range] : range);
    } else if (e.metaKey || e.ctrlKey) {
      const next = new Set(selected);
      if (!next.delete(row.path)) next.add(row.path);
      selected = next;
      anchor = row.path;
    } else {
      select(row);
    }
    ui.selectedTrackId = row.file?.track_id ?? null;
  }

  function onKey(e: KeyboardEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("input, textarea, select, [role=slider], [contenteditable=true], nav")) return;
    if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "a") {
      e.preventDefault(); // not the whole window
      selected = new Set(rows.map((r) => r.path));
    }
  }

  // A DJ controller's library knob (`krate:browse`) moves the selection.
  $effect(() => {
    const onBrowse = (ev: Event) => {
      const d = (ev as CustomEvent<{ kind: string; steps?: number }>).detail;
      if (d.kind !== "move" || ui.browseFocus !== "tracks" || !rows.length || !d.steps) return;
      const at = rows.findIndex((r) => r.path === anchor);
      const index = at < 0 ? 0 : Math.min(rows.length - 1, Math.max(0, at + d.steps));
      select(rows[index]);
      if (!viewport) return;
      const top = index * ui.rowHeight;
      if (top < viewport.scrollTop) viewport.scrollTop = top;
      else if (top + ui.rowHeight > viewport.scrollTop + viewportHeight) viewport.scrollTop = top + ui.rowHeight - viewportHeight;
    };
    window.addEventListener("krate:browse", onBrowse);
    return () => window.removeEventListener("krate:browse", onBrowse);
  });

  function activate(row: Row) {
    if (!row.file) onopen(row.path);
    else if (row.file.track_id !== null) runPrimaryTrackAction(row.file.track_id);
    else flash("Add this song to OpenCrate or one of its playlists first, then you can play it", 6000);
  }

  // ---- Adding ----

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);

  /** The selected rows in list order; `row` alone if it isn't one of them. */
  const withSelection = (row: Row) => (selected.has(row.path) ? rows.filter((r) => selected.has(r.path)) : [row]);
  const what = (these: Row[]) =>
    these.length === 1 ? `"${these[0].name}"` : `${these.length} ${these.every((r) => r.file) ? "songs" : "items"}`;

  /** OpenCrate's playlists as menu items (folders as submenus), after "New
   * playlist…"; choosing one adds `these` to it. */
  async function playlistItems(these: Row[], x: number, y: number): Promise<MenuItem[]> {
    if (own === null) return [];
    const library = own;
    const paths = these.map((r) => r.path);
    const lists = await listPlaylists(library).catch(() => [] as PlaylistRow[]);
    const level = (parent: number | null, prefix: string): MenuItem[] =>
      lists
        .filter((p) => p.parent_id === parent)
        .map((p) => {
          const at = prefix ? `${prefix} / ${p.name}` : p.name;
          if (!p.is_folder) return { label: p.name, hint: `${p.track_count} tracks`, action: () => void onadd(paths, false, at) };
          const inner = level(p.id, at);
          return { label: p.name, submenu: inner.length ? inner : [{ label: "Empty folder", disabled: true }] };
        });
    const create = async (name: string) => {
      if (await savePlaylistEdits(library, [{ kind: "create", path: name, folder: false }], "New playlist")) {
        await onadd(paths, false, name);
      }
    };
    return [
      {
        label: "New playlist…",
        action: () =>
          window.dispatchEvent(
            new CustomEvent("krate:ask-name", {
              detail: { x, y, title: "New playlist", value: these.length === 1 && !these[0].file ? these[0].name : "", done: create },
            }),
          ),
      },
      ...level(null, ""),
    ];
  }

  async function openMenu(e: MouseEvent, row: Row) {
    e.preventDefault();
    const { clientX: x, clientY: y } = e;
    if (!selected.has(row.path)) select(row);
    const these = withSelection(row);
    const ids = these.flatMap((r) => (r.file?.track_id != null ? [r.file.track_id] : []));
    const items: MenuItem[] = [];
    if (!row.file) items.push({ label: "Open", action: () => onopen(row.path) });
    // Songs that are in OpenCrate can do what they can in its track list.
    if (row.file?.track_id != null && ids.length === these.length) {
      const id = row.file.track_id;
      items.push(
        ...trackMenu()
          .filter((a) => a.shown?.() ?? true)
          .map((a) => ({ label: a.label(), hint: a.hint?.(), action: () => a.run(id, ids) })),
      );
    }
    items.push({ label: `Add ${what(these)} to playlist`, submenu: await playlistItems(these, x, y) });
    if (ids.length < these.length) {
      items.push({ label: `Add ${what(these)} to OpenCrate`, hint: "Into its library, without a playlist", action: () => void onadd(these.map((r) => r.path), false) });
    }
    menu = { x, y, items };
  }

  /** The button above the list: adds the selection. */
  async function addButton(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const these = rows.filter((row) => selected.has(row.path));
    if (these.length) menu = { x: r.left, y: r.bottom + 4, items: await playlistItems(these, r.left, r.bottom) };
  }

  const count = $derived.by(() => {
    if (!listing) return "";
    const n = (k: number, one: string) => `${k.toLocaleString()} ${one}${k === 1 ? "" : "s"}`;
    const parts = [n(listing.files.length, "song")];
    if (listing.folders.length) parts.unshift(n(listing.folders.length, "folder"));
    return parts.join(", ") + (listing.truncated ? " (first matches only)" : "");
  });
</script>

<svelte:window onkeydown={onKey} onfocus={() => void read()} />

<div class="table" style={rowVars(ui.rowHeight)}>
  <div class="bar">
    <div class="crumbs">
      {#each crumbs(path) as c, i (c.path)}
        {#if i > 0}<span class="sep">›</span>{/if}
        <button class="crumb" class:here={c.path === path} title={c.path} onclick={() => onopen(c.path)}>{c.name}</button>
      {/each}
    </div>
    <span class="count">{count}</span>
    <button class="secondary compact" disabled={!selected.size || own === null} onclick={addButton}>Add to playlist ▾</button>
  </div>
  <div class="header row">
    <span></span>
    {#each COLUMNS as c (c.key)}
      <button class="cell" class:right={c.right} class:active={sort === c.key} onclick={() => sortBy(c.key)} title="Click to sort">
        {c.label}{#if sort === c.key}<span class="arrow">{descending ? "▼" : "▲"}</span>{/if}
      </button>
    {/each}
  </div>
  <div
    class="viewport"
    role="rowgroup"
    bind:this={viewport}
    bind:clientHeight={viewportHeight}
    onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
  >
    {#if error}
      <p class="message error">{error}</p>
    {:else if listing && rows.length === 0}
      <p class="message">{search ? "Nothing in this folder matches your search." : "No music in this folder."}</p>
    {/if}
    <div class="spacer" style:height="{rows.length * ui.rowHeight}px">
      {#each visible as row, i (row.path)}
        {@const index = first + i}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="row"
          class:odd={index % 2 === 1}
          class:selected={selected.has(row.path)}
          class:played={ui.played.has(row.path)}
          style:transform="translateY({index * ui.rowHeight}px)"
          role="row"
          tabindex="-1"
          aria-selected={selected.has(row.path)}
          title={row.path}
          onclick={(e) => click(e, row)}
          ondblclick={() => activate(row)}
          oncontextmenu={(e) => void openMenu(e, row)}
          use:dragSource={{
            payload: () => {
              const these = withSelection(row);
              return {
                kind: "files",
                id: row.file?.track_id ?? null,
                paths: these.map((r) => r.path),
                label: these.length > 1 ? what(these) : row.name,
              };
            },
          }}
        >
          <span class="mark" title={row.file?.track_id != null ? "In OpenCrate" : undefined}>{row.file?.track_id != null ? "✓" : ""}</span>
          {#if row.file}
            {#each COLUMNS as c (c.key)}
              <span class="cell" class:right={c.right}>
                {cell(row.file, c.key)}
                {#if c.key === "title" && row.file.online_only}<span class="cloud">Only in the cloud</span>{/if}
              </span>
            {/each}
          {:else}
            <span class="cell folder">📁 {row.name}</span>
          {/if}
        </div>
      {/each}
    </div>
  </div>
</div>
{#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}

<style>
  .table {
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1;
    font-size: 13px;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 5px 10px;
    border-bottom: 1px solid var(--border);
  }
  .crumbs {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }
  .crumb {
    background: none;
    border: none;
    padding: 0;
    font: inherit;
    color: var(--muted);
    cursor: pointer;
  }
  .crumb:hover,
  .crumb.here {
    color: var(--text);
  }
  .sep {
    margin: 0 6px;
    color: var(--muted);
  }
  .count {
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
  }
  .row {
    display: grid;
    grid-template-columns: 24px minmax(160px, 3fr) minmax(90px, 2fr) minmax(80px, 1.5fr) minmax(70px, 1.2fr) 52px 72px 76px 104px;
    height: var(--row-h);
    font-size: var(--row-font);
    align-items: center;
  }
  .header.row {
    height: 28px;
    flex: none;
    font-size: 13px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
  }
  .header .cell {
    height: 100%;
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
  }
  .header .cell.active {
    color: var(--text);
  }
  .header .cell.right,
  .right {
    text-align: right;
    font-variant-numeric: tabular-nums;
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
  .folder {
    grid-column: 2 / -1;
  }
  .mark {
    text-align: center;
    color: var(--ok);
  }
  .cloud {
    color: var(--muted);
    font-style: italic;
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
  .row.played {
    color: var(--played);
  }
  .row.selected {
    background: var(--accent-bg);
    box-shadow: inset 0 -1px 0 color-mix(in srgb, var(--bg) 55%, transparent);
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
</style>
