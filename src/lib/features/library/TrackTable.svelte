<script lang="ts">
  // Virtualised track list: only the rows in view (plus a small buffer) are
  // in the DOM, and rows are fetched from Rust in pages as you scroll, so a
  // 50k-track library costs the same as a 50-track one.
  import { untrack } from "svelte";
  import MiniWave from "$lib/features/library/MiniWave.svelte";
  import { thumbs, wantThumbs } from "$lib/artwork.svelte";
  import { getInlineEdit, runPrimaryTrackAction, trackMenu, trackSubmenus } from "./actions";
  import { dragScroll, dragSource, dropZone, type Point } from "$lib/drag.svelte";
  import { ui } from "$lib/ui.svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { rowVars } from "$lib/features/library/rows";
  import { COLUMN_MIN, hiddenColumns, layout, saveLayout, setColumnShown } from "$lib/features/library/layout.svelte";
  import { listPlaylists, playlistPath, queryTracks, removeOwnTracks, type PlaylistRow, type SortColumn, type TrackQuery, type TrackRow } from "$lib/api";
  import { savePlaylistEdits } from "./playlistEdits";
  import { ask } from "$lib/dialog.svelte";
  import { displayKey } from "$lib/keyNotation";
  import { forgetSaved, key, rate, ratingOverrides } from "./ratings.svelte";
  import { flash } from "$lib/status.svelte";

  interface Props {
    sourceId: number | null;
    playlistId: number | null;
    /** A smart playlist is open: its list is read-only (no playlist edits, no reordering). */
    smartId?: number | null;
    /** OpenCrate can edit the library's playlists (not XML or a stick). */
    editable: boolean;
    /** The open library is OpenCrate's own: its tracks can be removed from it. */
    own?: boolean;
    search: string;
    /** Bumped when the library was re-imported, to reload rows. */
    revision: number;
  }
  let { sourceId, playlistId, smartId = null, editable, own = false, search, revision }: Props = $props();

  // Row height comes from Settings → Appearance → Track list size.
  const ROW_HEIGHT = $derived(ui.rowHeight);
  const PAGE_SIZE = 200;
  const OVERSCAN = 10;

  interface Column {
    /** "waveform" is the preview column (Settings → Appearance); "data" says whose
     * cues and grid the track uses; neither is sortable. */
    key: SortColumn | "waveform" | "data" | "tags";
    label: string;
    width: string;
    cell: (t: TrackRow) => string;
    /** Shown when hovering the cell. */
    hint?: (t: TrackRow) => string;
    align?: "right";
  }

  const columns: Column[] = [
    { key: "title", label: "Title", width: "minmax(180px, 3fr)", cell: (t) => t.title },
    { key: "waveform", label: "Waveform", width: "minmax(120px, 1.5fr)", cell: () => "" },
    { key: "artist", label: "Artist", width: "minmax(140px, 2fr)", cell: (t) => t.artist },
    { key: "album", label: "Album", width: "minmax(100px, 1.5fr)", cell: (t) => t.album },
    { key: "genre", label: "Genre", width: "minmax(80px, 1fr)", cell: (t) => t.genre },
    { key: "bpm", label: "BPM", width: "64px", align: "right", cell: (t) => (t.bpm ? t.bpm.toFixed(1) : "") },
    { key: "key", label: "Key", width: "52px", cell: (t) => displayKey(t.musical_key, ui.keyNotation) },
    {
      key: "data",
      label: "Cues/Grid",
      width: "84px",
      // One tag when the cues and the grid come from the same place, else both ("RB/OC").
      cell: (t) => (t.cues_from === t.grid_from ? (t.cues_from ?? "") : `${t.cues_from ?? "–"}/${t.grid_from ?? "–"}`),
      hint: (t) => `Cues and loops: ${t.cues_label ?? "none"}\nBeatgrid: ${t.grid_label ?? "none"}\n(RB = Rekordbox, EDJ = Engine DJ, OC = OpenCrate's own)`,
    },
    { key: "duration", label: "Time", width: "60px", align: "right", cell: (t) => formatTime(t.duration_ms) },
    { key: "rating", label: "Rating", width: "92px", cell: (t) => (t.rating ? "★".repeat(t.rating) : "") },
    { key: "year", label: "Year", width: "52px", align: "right", cell: (t) => (t.year ? String(t.year) : "") },
    { key: "date_added", label: "Added", width: "92px", cell: (t) => t.date_added ?? "" },
    { key: "format", label: "Format", width: "70px", cell: (t) => formatName(t.file_kind) },
    { key: "bitrate", label: "Bitrate", width: "72px", align: "right", cell: (t) => (t.bitrate_kbps ? `${t.bitrate_kbps} kbps` : "") },
    { key: "label", label: "Label", width: "minmax(80px, 1fr)", cell: (t) => t.label },
    { key: "comment", label: "Comment", width: "minmax(120px, 1.5fr)", cell: (t) => t.comment },
    // The user's own tags (Tags in the right-click menu); not sortable, not editable here.
    { key: "tags", label: "Tags", width: "minmax(80px, 1.2fr)", cell: (t) => (t.tags ?? []).join(", "), hint: (t) => (t.tags ?? []).join("\n") },
  ];
  // "MP3 File" → "MP3"; Engine calls some AIFF files "AIF File".
  function formatName(kind: string): string {
    const name = kind.replace(/ File$/i, "").toUpperCase();
    return name === "AIF" ? "AIFF" : name;
  }
  // Columns in the user's order (drag headers), with the widths they set
  // (drag a header's right edge). Album art gets its own narrow column
  // (Settings → Appearance can hide it).
  const ordered = $derived.by(() => {
    const byKey = new Map(columns.map((c) => [c.key as string, c]));
    const out: Column[] = [];
    for (const k of layout.columnOrder) {
      const c = byKey.get(k);
      if (c) {
        out.push(c);
        byKey.delete(k);
      }
    }
    return [...out, ...byKey.values()].filter(
      (c) => c.key === "title" || (!hiddenColumns().includes(c.key) && (c.key !== "waveform" || ui.listWave.place === "column")),
    );
  });
  const gridTemplate = $derived(
    (ui.showArtwork ? "34px " : "") +
      ordered.map((c) => (layout.columnWidths[c.key] ? `${layout.columnWidths[c.key]}px` : c.width)).join(" "),
  );

  // Resizing a column by its header's right edge.
  let resizingCol: string | null = $state(null);
  let swallowClick = false;
  function startColumnResize(e: PointerEvent, key: string) {
    e.preventDefault();
    e.stopPropagation();
    const grip = e.currentTarget as HTMLElement;
    const cell = grip.parentElement as HTMLElement;
    grip.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startW = cell.getBoundingClientRect().width;
    resizingCol = key;
    const move = (ev: PointerEvent) => {
      layout.columnWidths[key] = Math.round(Math.max(COLUMN_MIN, startW + ev.clientX - startX));
    };
    const up = () => {
      resizingCol = null;
      swallowClick = true;
      setTimeout(() => (swallowClick = false), 0);
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
      saveLayout();
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  }

  // Moving a column by dragging its header.
  let dropAt: { key: string; after: boolean } | null = $state(null);
  const isAfter = (at: Point, node: HTMLElement) => {
    const r = node.getBoundingClientRect();
    return at.x > r.left + r.width / 2;
  };
  function columnOver(moved: string, key: string, at: Point, node: HTMLElement) {
    if (moved === key) return;
    const after = isAfter(at, node);
    if (dropAt?.key !== key || dropAt.after !== after) dropAt = { key, after };
  }
  function columnDrop(moved: string, key: string, at: Point, node: HTMLElement) {
    if (moved === key) return;
    const keys = ordered.map((c) => c.key as string).filter((k) => k !== moved);
    const i = keys.indexOf(key);
    keys.splice(isAfter(at, node) ? i + 1 : i, 0, moved);
    layout.columnOrder = keys;
    saveLayout();
  }
  function resetColumns() {
    layout.columnOrder = [];
    layout.columnWidths = {};
    layout.hiddenColumns = null;
    saveLayout();
  }

  let sort: SortColumn = $state("title");
  let descending = $state(false);
  let total = $state(0);
  let error = $state("");
  // Fetched pages, keyed by page index. A plain Map inside $state is
  // reactive in Svelte 5 when reassigned, so we replace it on change.
  let pages = $state(new Map<number, TrackRow[]>());
  let selectedId: number | null = $state(null);
  /** Selected tracks (⌘/Ctrl-click adds or removes one, Shift-click a
   * range from `anchor`, the row clicked last). */
  let selected = $state(new Set<number>());
  let anchor: number | null = null;

  function clickRow(e: MouseEvent, index: number, track: TrackRow) {
    if (e.shiftKey && anchor !== null) {
      const next = e.metaKey || e.ctrlKey ? new Set(selected) : new Set<number>();
      for (let i = Math.min(anchor, index); i <= Math.max(anchor, index); i++) {
        const t = trackAt(i);
        if (t) next.add(t.id);
      }
      selected = next;
    } else if (e.metaKey || e.ctrlKey) {
      const next = new Set(selected);
      if (next.has(track.id)) next.delete(track.id);
      else next.add(track.id);
      selected = next;
      anchor = index;
    } else {
      selected = new Set([track.id]);
      anchor = index;
    }
    selectedId = track.id;
    ui.selectedTrackId = track.id;
  }

  // ---- Editing a cell in place (like Rekordbox): the first click selects the
  // track, a click on a text cell of the already selected track edits it. ----

  /** Columns that can be edited, and the field they change. */
  const EDITABLE: Partial<Record<Column["key"], string>> = { title: "title", artist: "artist", album: "album", genre: "genre", label: "label", comment: "comment", year: "year" };
  let editing: { id: number; key: Column["key"] } | null = $state(null);
  let draft = $state("");
  let editTimer: ReturnType<typeof setTimeout> | undefined;
  /** A cell was being edited when the mouse went down: that click only ends
   * the edit (the field's blur saves it), it doesn't start another. */
  let endsEdit = false;

  /** A click on a cell: if its track was the only one selected, start editing
   * after a moment (a double-click, which loads the track, cancels it). */
  function cellClick(e: MouseEvent, track: TrackRow, col: Column) {
    clearTimeout(editTimer);
    if (endsEdit) {
      endsEdit = false;
      return;
    }
    if (!editable || !getInlineEdit() || !EDITABLE[col.key]) return;
    if (e.shiftKey || e.metaKey || e.ctrlKey || e.altKey) return;
    if (editing) return;
    if (selected.size !== 1 || !selected.has(track.id)) return;
    editTimer = setTimeout(() => {
      draft = col.cell(track);
      editing = { id: track.id, key: col.key };
    }, 300);
  }

  /** Focus the input and select its text. */
  function focusSelect(node: HTMLInputElement) {
    node.focus();
    node.select();
  }

  /** Show a saved value in the list straight away (the libraries re-read later). */
  function patchRow(id: number, field: string, value: string) {
    const next = new Map<number, TrackRow[]>();
    for (const [i, rows] of pages) {
      next.set(i, rows.map((r) => (r.id === id ? ({ ...r, [field]: field === "year" ? (value ? Number(value) : null) : value } as TrackRow) : r)));
    }
    pages = next;
  }

  async function commitEdit(track: TrackRow, col: Column) {
    const save = getInlineEdit();
    const field = EDITABLE[col.key];
    const value = draft.trim();
    editing = null;
    if (!save || !field || value === col.cell(track)) return;
    if (field === "year" && value && !/^\d{1,4}$/.test(value)) {
      flash("The year has to be a number", 6000);
      return;
    }
    try {
      await save(track.id, field, value);
      patchRow(track.id, field, value);
    } catch (e) {
      flash(`Couldn't change it: ${e}`, 10000);
    }
  }

  /** The loaded selected rows in list order; `track` alone if it isn't
   * one of them. */
  function selectionWith(track: TrackRow): TrackRow[] {
    if (!selected.has(track.id)) return [track];
    return [...pages.entries()]
      .sort(([a], [b]) => a - b)
      .flatMap(([, rows]) => rows)
      .filter((r) => selected.has(r.id));
  }

  // ---- Reordering a playlist by dragging tracks ----
  /** The dragged row (in this list) and the row it's over. */
  let dragIndex: number | null = $state(null);
  // Where a dragged track would go: the gap before row `dropGap` (`total` =
  // after the last row), from where the pointer is within the row.
  let dropGap: number | null = $state(null);
  /** The gap a pointer at `y` over row `index` (`node`) points at. */
  const gapAt = (index: number, y: number, node: HTMLElement) => {
    const r = node.getBoundingClientRect();
    return y < r.top + r.height / 2 ? index : index + 1;
  };
  const reorderable = $derived.by(() => playlistId !== null && sourceId !== null && sort === "position" && !descending);
  const trackAt = (i: number) => pages.get(Math.floor(i / PAGE_SIZE))?.[i % PAGE_SIZE];

  /** Rearrange the loaded rows at once (the save follows in the
   * background). Skipped (false) unless all of the list's rows are loaded:
   * then the reread after saving shows it. */
  function changeRows(fn: (rows: TrackRow[]) => TrackRow[]): boolean {
    const all: TrackRow[] = [];
    for (let i = 0; i * PAGE_SIZE < total; i++) {
      const page = pages.get(i);
      if (!page) return false;
      all.push(...page);
    }
    const rows = fn(all).map((r, i) => ({ ...r, position: i + 1 }));
    const next = new Map<number, TrackRow[]>();
    for (let i = 0; i * PAGE_SIZE < rows.length; i++) next.set(i, rows.slice(i * PAGE_SIZE, (i + 1) * PAGE_SIZE));
    pages = next;
    total = rows.length;
    return true;
  }

  // A save failed: show the list as it really is.
  $effect(() => {
    const reload = () => {
      const q = untrack(baseQuery);
      generation += 1;
      loading.clear();
      for (const index of untrack(() => [...pages.keys()])) void loadPage(index, q, generation);
    };
    window.addEventListener("krate:playlists-reload", reload);
    return () => window.removeEventListener("krate:playlists-reload", reload);
  });

  async function dropOnRow(gap: number) {
    const from = dragIndex;
    dragIndex = dropGap = null;
    if (from === null) return;
    if (playlistId === null || sourceId === null) return;
    const dragged = trackAt(from);
    if (!dragged) return;
    const moving = selectionWith(dragged);
    const ids = new Set(moving.map((r) => r.id));
    // The track the moved ones go in front of: the first one at or after
    // the gap that isn't being moved (none: to the end).
    let at = gap;
    while (at < total && ids.has(trackAt(at)?.id ?? -1)) at += 1;
    const before = at < total ? trackAt(at)?.location : undefined;
    if (at < total && before === undefined) return; // that page isn't loaded
    // Dropped where they already are (one block, gap inside or next to it):
    // nothing to do.
    const rows = [...Array(total).keys()].filter((i) => ids.has(trackAt(i)?.id ?? -1));
    if (rows.length === moving.length && rows.every((r, k) => r === rows[0] + k) && at === rows[rows.length - 1] + 1) {
      return;
    }
    const [source, list] = [sourceId, playlistId];
    changeRows((rows) => {
      const rest = rows.filter((r) => !ids.has(r.id));
      const at = before === undefined ? -1 : rest.findIndex((r) => r.location === before);
      rest.splice(at < 0 ? rest.length : at, 0, ...moving);
      return rest;
    });
    const path = await playlistPath(list);
    await savePlaylistEdits(
      source,
      [{ kind: "move_tracks", path, locations: moving.map((r) => r.location), before: before ?? undefined }],
      "Moved in playlist",
    );
  }

  const ratingOf = (t: TrackRow) =>
    (sourceId !== null ? ratingOverrides[key(sourceId, t.location)] : undefined) ?? t.rating ?? 0;

  /** Take `these` out of the open playlist; asks first unless `now`
   * (⌘/Ctrl-Delete, as in Rekordbox). The tracks stay in the collection. */
  async function removeFromPlaylist(these: TrackRow[], now: boolean) {
    if (playlistId === null || sourceId === null || !these.length) return;
    const [source, list] = [sourceId, playlistId];
    if (!now) {
      const what = these.length > 1 ? `${these.length} tracks` : `"${these[0].title}"`;
      const ok = await ask(`Remove ${what} from this playlist? The tracks stay in your collection. A backup is made first.`, {
        title: "Remove from playlist?",
        kind: "warning",
        okLabel: "Remove",
      });
      if (!ok) return;
    }
    const ids = new Set(these.map((r) => r.id));
    changeRows((rows) => rows.filter((r) => !ids.has(r.id)));
    selected = new Set();
    const path = await playlistPath(list);
    await savePlaylistEdits(
      source,
      [{ kind: "remove_tracks", path, locations: these.map((r) => r.location) }],
      "Removed from playlist",
    );
  }

  /** Take `these` out of OpenCrate's library, and so out of all its
   * playlists. Always asks: the audio files stay where they are. */
  async function removeFromLibrary(these: TrackRow[]) {
    if (!own || !these.length) return;
    const what = these.length > 1 ? `${these.length} tracks` : `"${these[0].title}"`;
    const ok = await ask(
      `Remove ${what} from the OpenCrate library? ${these.length > 1 ? "They leave" : "It leaves"} all OpenCrate playlists too. The music files on your disk are not deleted.`,
      { title: "Remove from library?", kind: "warning", okLabel: "Remove" },
    );
    if (!ok) return;
    try {
      const n = await removeOwnTracks(these.map((r) => r.id));
      selected = new Set();
      flash(`Removed ${n.toLocaleString()} ${n === 1 ? "track" : "tracks"} from the OpenCrate library`, 6000);
    } catch (e) {
      flash(`Couldn't remove: ${e}`, 10000);
    }
    window.dispatchEvent(new Event("krate:sources-reload"));
    window.dispatchEvent(new Event("krate:playlists-reload"));
    revision += 1;
  }

  // 0-5 rates the selected tracks; Delete / Backspace removes them from the
  // open playlist (⌘/Ctrl too: without asking), or, in OpenCrate's main
  // library, from the library (always asks). Not while typing, on a
  // slider or in the sidebar (which deletes playlists with these keys).
  function onKey(e: KeyboardEvent) {
    const el = e.target as HTMLElement | null;
    if (el?.closest("input, textarea, select, [role=slider], [contenteditable=true], nav")) return;
    if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "a") {
      e.preventDefault(); // not the whole window
      void selectAll();
      return;
    }
    if ((e.key === "Delete" || e.key === "Backspace") && !e.altKey && own && playlistId === null && smartId === null && selected.size) {
      e.preventDefault();
      void removeFromLibrary([...pages.values()].flat().filter((x) => selected.has(x.id)));
      return;
    }
    if ((e.key === "Delete" || e.key === "Backspace") && !e.altKey && playlistId !== null && selected.size) {
      e.preventDefault();
      const rows = [...pages.values()].flat().filter((x) => selected.has(x.id));
      void removeFromPlaylist(rows, e.metaKey || e.ctrlKey);
      return;
    }
    if (selectedId === null || e.metaKey || e.ctrlKey || e.altKey || !/^[0-5]$/.test(e.key)) return;
    if (sourceId === null) return;
    const ids = selected.size ? selected : new Set([selectedId]);
    const rows = [...pages.values()].flat().filter((x) => ids.has(x.id));
    if (rows.length) e.preventDefault();
    for (const t of rows) rate(sourceId, t.location, Number(e.key));
  }

  // A DJ controller's library knob (`krate:browse`): move the selection.
  $effect(() => {
    const onBrowse = (ev: Event) => {
      const d = (ev as CustomEvent<{ kind: string; steps?: number }>).detail;
      if (d.kind === "move" && ui.browseFocus === "tracks") void step(d.steps ?? 0);
    };
    window.addEventListener("krate:browse", onBrowse);
    return () => window.removeEventListener("krate:browse", onBrowse);
  });

  /** Select the track `steps` rows from the selected one, and keep it in view. */
  async function step(steps: number) {
    if (!total || !steps) return;
    const index = anchor === null ? 0 : Math.min(total - 1, Math.max(0, anchor + steps));
    anchor = index; // the next turn of the knob counts from here at once
    if (viewport) {
      const top = index * ROW_HEIGHT;
      if (top < viewport.scrollTop) viewport.scrollTop = top;
      else if (top + ROW_HEIGHT > viewport.scrollTop + viewportHeight) viewport.scrollTop = top + ROW_HEIGHT - viewportHeight;
    }
    if (!trackAt(index)) await loadPage(Math.floor(index / PAGE_SIZE), baseQuery(), generation);
    const track = trackAt(index);
    if (!track || anchor !== index) return;
    selected = new Set([track.id]);
    selectedId = track.id;
    ui.selectedTrackId = track.id;
  }

  let viewport: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  // The header row scrolls sideways with the list (columns wider than the
  // window), so each heading stays above its column.
  let header: HTMLDivElement | undefined = $state();
  function onScroll(e: Event) {
    const el = e.currentTarget as HTMLDivElement;
    scrollTop = el.scrollTop;
    if (header && header.scrollLeft !== el.scrollLeft) header.scrollLeft = el.scrollLeft;
  }
  let viewportHeight = $state(600);

  // Inside a playlist, default to playlist order. A playlist read again
  // (`revision`) can have a new id: it keeps the order the user chose.
  let sortedFor: { playlist: number | null; revision: number } | null = null;
  $effect(() => {
    const before = sortedFor;
    sortedFor = { playlist: playlistId, revision };
    if (before && before.playlist === playlistId) return;
    if (before && before.playlist !== null && playlistId !== null && before.revision !== revision) return;
    sort = playlistId !== null ? "position" : "title";
    descending = false;
  });

  // Each distinct query gets a generation number; responses from an older
  // generation (e.g. the user kept typing) are ignored.
  let generation = 0;
  const loading = new Set<number>();

  function baseQuery(): Omit<TrackQuery, "offset" | "limit"> {
    return { source_id: sourceId, playlist_id: playlistId, smart_id: smartId, search, sort, descending };
  }

  // Re-run whenever the query inputs change: from scratch, except when the
  // library was just read again (`revision`, e.g. after an edit): then the
  // rows on screen stay and are refetched in place, without a flash or a
  // jump to the top.
  let lastRevision = -1;
  $effect(() => {
    const q = baseQuery();
    const reread = lastRevision !== -1 && revision !== lastRevision;
    lastRevision = revision;
    // Untracked: it goes through all ratings set here, so this would run
    // again (and jump to the top) at every click on a star.
    untrack(forgetSaved);
    generation += 1;
    loading.clear();
    if (reread) {
      const shown = untrack(() => [...pages.keys()]);
      for (const index of shown.length ? shown : [0]) void loadPage(index, q, generation);
      return;
    }
    pages = new Map();
    total = 0;
    error = "";
    selected = new Set();
    anchor = null;
    if (viewport) viewport.scrollTop = 0;
    scrollTop = 0;
    void loadPage(0, q, generation);
  });

  /** ⌘/Ctrl-A: every track in the list. Reads the pages not loaded yet
   * (the other actions work on loaded rows). */
  async function selectAll() {
    const q = baseQuery();
    const gen = generation;
    for (let i = 0; i * PAGE_SIZE < total; i++) {
      if (!pages.has(i)) await loadPage(i, q, gen);
      if (gen !== generation) return;
    }
    const ids = new Set<number>();
    for (const rows of pages.values()) for (const r of rows) ids.add(r.id);
    selected = ids;
    if (selectedId === null) {
      const first = trackAt(0);
      if (first) {
        selectedId = first.id;
        ui.selectedTrackId = first.id;
      }
    }
    anchor = anchor ?? 0;
  }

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
    if (!ui.showArtwork) return;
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
  // Items come from other features (e.g. the player's "Load to Deck").
  async function openMenu(x: number, y: number, trackId: number) {
    const t = [...pages.values()].flat().find((r) => r.id === trackId);
    const ids = t ? selectionWith(t).map((r) => r.id) : [trackId];
    const items: MenuItem[] = trackMenu()
      .filter((a) => a.shown?.() ?? true)
      .map((a) => ({ label: a.label(), hint: a.hint?.(), action: () => a.run(trackId, ids) }));
    for (const sm of trackSubmenus()) {
      items.push({ label: sm.label(ids), hint: sm.hint?.(), submenu: await sm.items(trackId, ids, x, y) });
    }
    if (editable && sourceId !== null && t) {
      const these = selectionWith(t);
      const lists = await listPlaylists(sourceId).catch(() => [] as PlaylistRow[]);
      const source = sourceId;
      items.push({
        label: these.length > 1 ? `Add ${these.length} tracks to playlist` : "Add to playlist",
        submenu: [
          {
            // The sidebar asks for the name and saves the playlist with these tracks.
            label: these.length > 1 ? `New playlist from ${these.length} tracks…` : "New playlist from track…",
            action: () =>
              window.dispatchEvent(
                new CustomEvent("krate:new-playlist", { detail: { sourceId: source, locations: these.map((r) => r.location), x, y } }),
              ),
          },
          ...playlistItems(source, lists, these),
        ],
      });
    }
    // Inside a playlist: take the track out of it.
    if (editable && playlistId !== null && sourceId !== null && t) {
      const these = selectionWith(t);
      items.push({
        label: these.length > 1 ? `Remove ${these.length} tracks from playlist` : "Remove from playlist",
        hint: "⌫",
        action: () => void removeFromPlaylist(these, false),
      });
    }
    // OpenCrate's own library: remove the track from it (files stay).
    if (own && t) {
      const these = selectionWith(t);
      items.push({
        label: these.length > 1 ? `Remove ${these.length} tracks from library` : "Remove from library",
        ...(playlistId === null && smartId === null ? { hint: "⌫" } : {}),
        action: () => void removeFromLibrary(these),
      });
    }
    if (items.length > 0) menu = { x, y, items };
  }

  /** The library's playlists as menu items, folders as submenus; choosing
   * one adds `these` to it (tracks it has already are skipped). */
  function playlistItems(source: number, rows: PlaylistRow[], these: TrackRow[]): MenuItem[] {
    const ids = new Set(rows.map((p) => p.id));
    const children = new Map<number | null, PlaylistRow[]>();
    // Rows arrive ordered by position, so children stay in order (as in
    // the sidebar, a playlist whose folder is missing shows at the top).
    for (const p of rows) {
      const parent = p.parent_id !== null && ids.has(p.parent_id) ? p.parent_id : null;
      children.set(parent, [...(children.get(parent) ?? []), p]);
    }
    const level = (parent: number | null, prefix: string): MenuItem[] =>
      (children.get(parent) ?? []).map((p) => {
        const path = prefix ? `${prefix} / ${p.name}` : p.name;
        if (p.is_folder) {
          const inner = level(p.id, path);
          return { label: p.name, submenu: inner.length ? inner : [{ label: "Empty folder", disabled: true }] };
        }
        return {
          label: p.name,
          disabled: p.id === playlistId,
          hint: p.id === playlistId ? "Open now" : `${p.track_count} tracks`,
          // Dropping on the sidebar shows the new count at once; here the
          // sidebar and the open list read the playlists again when it's saved.
          action: () =>
            void savePlaylistEdits(
              source,
              [{ kind: "add_tracks", path, locations: these.map((r) => r.location) }],
              `Added to ${p.name}`,
            ).then((ok) => {
              if (ok) window.dispatchEvent(new Event("krate:playlists-reload"));
            }),
        };
      });
    return level(null, "");
  }
</script>

<svelte:window onkeydown={onKey} onpointerdowncapture={() => (endsEdit = editing !== null)} />

<div class="table" class:numbered={playlistId !== null} style:--grid={gridTemplate} style={rowVars(ROW_HEIGHT)}>
  <div
    class="header row"
    bind:this={header}
    class:col-resizing={resizingCol !== null}
    role="row"
    tabindex="-1"
    oncontextmenu={(e) => {
      e.preventDefault();
      // Show / hide columns (Title always stays), then reset.
      const hidden = hiddenColumns();
      menu = {
        x: e.clientX,
        y: e.clientY,
        items: [
          ...columns
            .filter((c) => c.key !== "title" && (c.key !== "waveform" || ui.listWave.place === "column"))
            .map((c) => ({
              label: `${hidden.includes(c.key) ? "\u2003" : "✓\u2002"}${c.label}`,
              action: () => setColumnShown(c.key, hidden.includes(c.key)),
            })),
          { label: "Reset columns", action: resetColumns, hint: "Standard columns, order and widths" },
        ],
      };
    }}
  >
    {#if playlistId !== null}
      <button class="cell num" class:active={sort === "position"} onclick={() => toggleSort("position")}>
        #
      </button>
    {/if}
    {#if ui.showArtwork}<span class="cell art-head" aria-label="Album art"></span>{/if}
    {#each ordered as col (col.key)}
      <button
        class="cell"
        class:right={col.align === "right"}
        class:active={sort === col.key}
        class:drop-before={dropAt?.key === col.key && !dropAt.after}
        class:drop-after={dropAt?.key === col.key && dropAt.after}
        onclick={() => !swallowClick && col.key !== "waveform" && col.key !== "data" && col.key !== "tags" && toggleSort(col.key)}
        use:dragSource={{
          payload: () => (resizingCol === null ? { kind: "column", key: col.key as string, label: col.label } : null),
          ignore: ".grip",
        }}
        use:dropZone={{
          accepts: (p) => p.kind === "column",
          over: (p, at, node) => p.kind === "column" && columnOver(p.key, col.key as string, at, node),
          leave: () => {
            if (dropAt?.key === col.key) dropAt = null;
          },
          drop: (p, at, node) => p.kind === "column" && columnDrop(p.key, col.key as string, at, node),
        }}
        title="Click to sort, drag to move, drag the right edge to resize"
      >
        {col.label}
        {#if sort === col.key}<span class="arrow">{descending ? "▼" : "▲"}</span>{/if}
        <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
        <span
          class="grip"
          class:on={resizingCol === col.key}
          onpointerdown={(e) => startColumnResize(e, col.key)}
          onclick={(e) => e.stopPropagation()}
          ondblclick={(e) => {
            e.stopPropagation();
            delete layout.columnWidths[col.key];
            saveLayout();
          }}
          title="Drag to resize (double-click: standard width)"
        ></span>
      </button>
    {/each}
  </div>

  <div
    class="viewport"
    role="rowgroup"
    bind:this={viewport}
    bind:clientHeight={viewportHeight}
    onscroll={onScroll}
    use:dragScroll
    use:dropZone={{
      // Below the last row: the track goes to the end.
      accepts: (p) => p.kind === "tracks" && reorderable && dragIndex !== null,
      over: () => (dropGap = total),
      drop: () => void dropOnRow(total),
    }}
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
          class:selected={track && selected.has(track.id)}
          class:played={track && ui.played.has(track.location)}
          style:transform="translateY({index * ROW_HEIGHT}px)"
          role="row"
          tabindex="-1"
          aria-selected={track !== undefined && selected.has(track.id)}
          onclick={(e) => track && clickRow(e, index, track)}
          ondblclick={() => {
            clearTimeout(editTimer);
            if (track) runPrimaryTrackAction(track.id);
          }}
          use:dragSource={{
            payload: () => {
              if (!track) return null;
              // All selected tracks when dragging one of them.
              const rows = selectionWith(track);
              return {
                kind: "tracks",
                id: track.id,
                locations: rows.map((r) => r.location),
                label: rows.length > 1 ? `${rows.length} tracks` : `${track.artist} - ${track.title}`,
              };
            },
            start: () => (dragIndex = index),
            end: () => (dragIndex = dropGap = null),
          }}
          use:dropZone={{
            accepts: (p) => p.kind === "tracks" && reorderable && dragIndex !== null,
            over: (_p, at, node) => (dropGap = gapAt(index, at.y, node)),
            leave: () => {
              if (dropGap === index || dropGap === index + 1) dropGap = null;
            },
            drop: (_p, at, node) => void dropOnRow(gapAt(index, at.y, node)),
          }}
          class:drop-below={dragIndex !== null && dropGap === index + 1}
          class:drop-above={dragIndex !== null && dropGap === 0 && index === 0}
          oncontextmenu={(e) => {
            if (!track) return;
            e.preventDefault();
            // Right-click outside the selection selects just that track.
            if (!selected.has(track.id)) {
              selected = new Set([track.id]);
              anchor = index;
            }
            selectedId = track.id;
            ui.selectedTrackId = track.id;
            void openMenu(e.clientX, e.clientY, track.id);
          }}
          title={track?.location}
        >
          {#if playlistId !== null}
            <span class="cell num">{index + 1}</span>
          {/if}
          {#if track && ui.showArtwork}
            <span class="cell artcell">
              <span class="art">
                {#if thumbs.get(track.id)}<img src={thumbs.get(track.id)} alt="" draggable="false" />{/if}
              </span>
            </span>
          {/if}
          {#if track}
            {#each ordered as col (col.key)}
              {#if col.key === "title"}
                <!-- The waveform sits faintly behind the title (or has its own column). -->
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                <span class="cell titled" onclick={(e) => cellClick(e, track, col)}>
                  {#if track.waveform && ui.listWave.place === "behind"}
                    <MiniWave heights={track.waveform} bands={track.waveform_bands} style={ui.listWave.style} shape={ui.listWave.shape} faint />
                  {/if}
                  {#if editing?.id === track.id && editing.key === col.key}
                    {@render editor(track, col)}
                  {:else}
                    <span class="label">{col.cell(track)}</span>
                  {/if}
                </span>
              {:else if col.key === "waveform"}
                <span class="cell wavecell">
                  {#if track.waveform}
                    <MiniWave heights={track.waveform} bands={track.waveform_bands} style={ui.listWave.style} shape={ui.listWave.shape} />
                  {/if}
                </span>
              {:else if col.key === "rating"}
                {@const r = ratingOf(track)}
                <span class="cell stars" role="group" aria-label="Rating">
                  {#each [1, 2, 3, 4, 5] as n (n)}
                    <button
                      class="star"
                      class:on={n <= r}
                      title={n === r ? "Clear rating" : `${n} star${n > 1 ? "s" : ""}`}
                      disabled={sourceId === null}
                      onclick={(e) => {
                        e.stopPropagation();
                        if (sourceId !== null) rate(sourceId, track.location, n === r ? 0 : n);
                      }}>★</button
                    >
                  {/each}
                </span>
              {:else}
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                <span class="cell" class:right={col.align === "right"} title={col.hint?.(track)} onclick={(e) => cellClick(e, track, col)}>
                  {#if editing?.id === track.id && editing.key === col.key}
                    {@render editor(track, col)}
                  {:else}
                    {col.cell(track)}
                  {/if}
                </span>
              {/if}
            {/each}
          {/if}
        </div>
      {/each}
    </div>
  </div>
  {#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
</div>

{#snippet editor(track: TrackRow, col: Column)}
  <input
    class="edit"
    type="text"
    bind:value={draft}
    use:focusSelect
    onclick={(e) => e.stopPropagation()}
    ondblclick={(e) => e.stopPropagation()}
    onpointerdown={(e) => e.stopPropagation()}
    onkeydown={(e) => {
      e.stopPropagation();
      if (e.key === "Enter") void commitEdit(track, col);
      else if (e.key === "Escape") editing = null;
    }}
    onblur={() => editing && void commitEdit(track, col)}
  />
{/snippet}

<style>
  .table {
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1;
    font-size: 13px;
  }
  .row.played {
    color: var(--played);
  }
  .row {
    /* Shift-click selects tracks, not text. */
    user-select: none;
    -webkit-user-select: none;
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
    /* Scrolled sideways in step with the list (see onScroll). */
    overflow: hidden;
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
  .header button.cell {
    position: relative;
  }
  .header.col-resizing {
    cursor: col-resize;
    user-select: none;
  }
  /* Always-visible divider at each header's right edge; it's also the
     handle for resizing (wider hit area than the line). */
  .grip {
    position: absolute;
    top: 5px;
    bottom: 5px;
    right: 0;
    width: 9px;
    cursor: col-resize;
    touch-action: none;
    background: linear-gradient(90deg, transparent 6px, var(--border) 6px, var(--border) 8px, transparent 8px);
  }
  .grip:hover,
  .grip.on {
    top: 2px;
    bottom: 2px;
    background: linear-gradient(90deg, transparent 5px, var(--accent) 5px, var(--accent) 8px, transparent 8px);
  }
  .header .cell.drop-before {
    box-shadow: inset 2px 0 0 var(--accent);
  }
  .header .cell.drop-after {
    box-shadow: inset -2px 0 0 var(--accent);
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
  /* Only holds the canvas, so it must fill the row itself (rows centre
     their cells, which would shrink it to nothing). */
  .wavecell {
    position: relative;
    align-self: stretch;
  }
  .titled .label {
    position: relative;
  }
  /* A cell being edited. */
  .edit {
    position: relative;
    width: 100%;
    min-width: 0;
    height: calc(var(--row-h) - 4px);
    padding: 0 4px;
    border: 1px solid var(--accent);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    user-select: text;
    -webkit-user-select: text;
  }
  .edit:focus {
    outline: none;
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
  .row.drop-below {
    box-shadow: inset 0 -2px 0 var(--accent);
  }
  .row.drop-above {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .stars {
    display: flex;
    gap: 1px;
  }
  .star {
    background: none;
    border: none;
    padding: 0 1px;
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
    color: var(--muted);
    opacity: 0.35;
  }
  .star.on {
    color: var(--warn);
    opacity: 1;
  }
  .row:hover .star:not(.on) {
    opacity: 0.6;
  }
  /* Selected rows stay separate (a whole selected list is not one blue
     block): a thin line between them and every other one a bit darker. */
  .row.selected {
    background: var(--accent-bg);
    box-shadow: inset 0 -1px 0 color-mix(in srgb, var(--bg) 55%, transparent);
  }
  .row.selected.odd {
    background: color-mix(in srgb, var(--accent-bg) 82%, var(--bg));
  }
  .row.selected.drop-below {
    box-shadow: inset 0 -2px 0 var(--accent);
  }
  .row.selected.drop-above {
    box-shadow: inset 0 2px 0 var(--accent);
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
