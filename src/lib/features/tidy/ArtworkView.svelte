<script lang="ts">
  // Tidy → Artwork: add missing covers from online lookups, shrink oversized
  // covers, undo either. Scan → pick → apply, like the other Tidy sections.
  import { onDestroy, onMount } from "svelte";
  import { ask, save } from "@tauri-apps/plugin-dialog";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getSettings, type SourceSpec } from "$lib/api";
  import { isCancelled, progressOf, setActivityText, track, trackRead } from "$lib/status.svelte";
  import {
    artApply,
    artExportPlaylist,
    artFind,
    artFindStop,
    stopApply,
    artHistory,
    artScan,
    artShrinkApply,
    artShrinkScan,
    artUndo,
    type ArtGap,
    type ArtMatch,
    type ArtworkSet,
    type ShrinkItem,
    type ShrinkReason,
  } from "./api";

  interface Props {
    /** null = OpenCrate's own library (every song once). */
    source: SourceSpec | null;
    /** Called after files/Engine changed, so imported libraries refresh. */
    onchanged: () => void;
  }
  let { source, onchanged }: Props = $props();

  const ROW_H = 72; // missing-artwork row height (px)
  const SROW_H = 36; // shrink row height (px)
  const BUFFER = 6; // extra rows rendered above/below the visible ones
  const REASONS: Record<ShrinkReason, string> = {
    too_big: "Too big",
    cmyk: "CMYK colours (many players can't show it)",
    unknown_format: "Unknown format",
    png: "PNG",
    progressive: "Progressive JPEG",
  };
  const fmtBytes = (n: number) => (n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);
  /** First/last (exclusive) row index to render for a scroll position. */
  function windowOf(scrollTop: number, height: number, rowH: number, n: number) {
    const first = Math.max(0, Math.floor(scrollTop / rowH) - BUFFER);
    const last = Math.min(n, Math.ceil((scrollTop + height) / rowH) + BUFFER);
    return { first, last };
  }
  const SOURCE_NAMES: Record<string, string> = {
    album: "Same album", folder: "Picture in folder", rekordbox: "Rekordbox", engine: "Engine DJ",
    itunes: "iTunes", deezer: "Deezer", discogs: "Discogs", musicbrainz: "MusicBrainz",
  };
  const sourceName = (s: string) => SOURCE_NAMES[s] ?? s;
  const imgOf = (o: { preview: string | null; image_url: string }) => o.preview ?? o.image_url;
  let lookingIn = $state("");
  // What each source did in the last lookup (art-find-stats), to help decide
  // which sources are worth having on.
  interface SourceStat { source: string; asked: number; exact: number; maybe: number; none: number; failed: number; total_ms: number }
  let lookupStats = $state<SourceStat[]>([]);
  const plural = (n: number, one: string, many: string) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
  const fmtDate = (s: number) => new Date(s * 1000).toLocaleString();

  // Which part is showing. The state of all three stays while you switch.
  type Sub = "missing" | "shrink" | "undo";
  let sub = $state<Sub>("missing");
  function showSub(next: Sub) {
    sub = next;
    // The lists are rebuilt when shown again, so start them at the top.
    scrollTop = 0;
    sScrollTop = 0;
  }

  let autoApply = $state(false);
  let error = $state("");
  let busy = $state<"" | "scan" | "find" | "apply" | "shrinkscan" | "shrink" | "undo">("");
  let progress = $state<{ done: number; total: number } | null>(null);

  // ---- Missing artwork ----
  let gaps: ArtGap[] | null = $state(null);
  let matches: Record<string, ArtMatch> = $state({});
  let ticked: Record<string, boolean> = $state({});
  let chosen: Record<string, number> = $state({});
  let sortKey = $state<"review" | "alpha" | "date">("review");
  let sortDesc = $state(false);
  let scrollTop = $state(0);
  let viewH = $state(400);
  let stopRequested = false;
  let looked = $state(false);
  let addResult: ArtworkSet | null = $state(null);
  let autoNote = $state("");

  // "Also tick Maybe matches": remembered per computer. `autoTicked` marks the
  // rows this box ticked, so switching it off only un-ticks those.
  const AUTO_KEY = "opencrate.art.tickMaybe";
  let tickMaybe = $state(false);
  try {
    tickMaybe = localStorage.getItem(AUTO_KEY) === "1";
  } catch {
    /* storage unavailable: default off */
  }
  let autoTicked: Record<string, boolean> = $state({});
  const isMaybe = (m: ArtMatch | undefined) => m?.options[0]?.confidence === "maybe";
  function setTickMaybe(on: boolean) {
    tickMaybe = on;
    try {
      localStorage.setItem(AUTO_KEY, on ? "1" : "0");
    } catch {
      /* ignore */
    }
    for (const loc of Object.keys(matches)) {
      if (on) {
        if (isMaybe(matches[loc]) && !ticked[loc]) {
          ticked[loc] = true;
          autoTicked[loc] = true;
        }
      } else if (autoTicked[loc]) {
        ticked[loc] = false;
      }
    }
    if (!on) autoTicked = {};
  }
  /** The user ticked/unticked or chose an option themselves. */
  const userTouched = (loc: string) => delete autoTicked[loc];

  // Preview panel and the one-track search form.
  let selected: string | null = $state(null);
  let imgSize = $state("");
  let scrollerEl: HTMLDivElement | undefined = $state();
  let searchLoc: string | null = $state(null);
  let sArtist = $state("");
  let sTitle = $state("");
  let sAlbum = $state("");
  let searching = $state(false);
  let searchNote = $state("");

  const rows: ArtGap[] = $derived(gaps ?? []);
  const label = (g: ArtGap) => (g.display || `${g.artist} - ${g.title}`).toLowerCase();
  // Review order: Maybe, then Exact, then No match / not searched yet.
  const rank = (loc: string) => {
    const c = matches[loc]?.options[0]?.confidence;
    return c === "maybe" ? 0 : c === "exact" ? 1 : 2;
  };
  const sorted = $derived.by(() => {
    const list = [...rows];
    const alpha = (a: ArtGap, b: ArtGap) => label(a).localeCompare(label(b));
    if (sortKey === "alpha") list.sort(alpha);
    else if (sortKey === "date") {
      // Newest first when descending; tracks without a date stay last.
      list.sort((a, b) => {
        if (a.date_added === b.date_added) return alpha(a, b);
        if (!a.date_added) return 1;
        if (!b.date_added) return -1;
        return a.date_added < b.date_added ? -1 : 1;
      });
    } else list.sort((a, b) => rank(a.location) - rank(b.location) || alpha(a, b));
    if (sortDesc) {
      if (sortKey === "date") {
        const dated = list.filter((g) => g.date_added).reverse();
        return [...dated, ...list.filter((g) => !g.date_added)];
      }
      list.reverse();
    }
    return list;
  });
  const counts = $derived.by(() => {
    let maybe = 0,
      exact = 0,
      none = 0,
      pendingCount = 0;
    for (const g of rows) {
      if (!(g.location in matches)) pendingCount++;
      const r = rank(g.location);
      if (r === 0) maybe++;
      else if (r === 1) exact++;
      else none++;
    }
    return { maybe, exact, none: none - pendingCount, pending: pendingCount };
  });
  const win = $derived(windowOf(scrollTop, viewH, ROW_H, sorted.length));
  const hasOptions = (loc: string) => (matches[loc]?.options.length ?? 0) > 0;
  const selGap = $derived(selected ? (rows.find((g) => g.location === selected) ?? null) : null);
  const selMatch = $derived(selGap ? matches[selGap.location] : undefined);
  const selOpt = $derived(selGap ? selMatch?.options[chosen[selGap.location] ?? 0] : undefined);
  const tickedCount = $derived(rows.filter((g) => ticked[g.location] && hasOptions(g.location)).length);

  // ---- Shrink ----
  let shrinkItems: ShrinkItem[] | null = $state(null);
  let shrinkSel: Record<string, boolean> = $state({});
  let sScrollTop = $state(0);
  let sViewH = $state(400);
  let shrinkResult: ArtworkSet | null = $state(null);
  const shrinkRows: ShrinkItem[] = $derived(shrinkItems ?? []);
  const sWin = $derived(windowOf(sScrollTop, sViewH, SROW_H, shrinkRows.length));
  // Fraction saved by shrinking (negative if the result is bigger).
  const saving = (r: ShrinkItem) => (r.before_bytes > 0 ? (r.before_bytes - r.after_bytes) / r.before_bytes : 0);
  const recommendedCount = $derived(shrinkRows.filter((r) => r.recommended).length);
  const shrinkCount = $derived(shrinkRows.filter((r) => shrinkSel[r.location]).length);
  const shrinkChosen = $derived(shrinkRows.filter((r) => shrinkSel[r.location]));
  // Net change in file size over the ticked covers (negative = bigger).
  const shrinkSaved = $derived(shrinkChosen.reduce((n, r) => n + (r.before_bytes - r.after_bytes), 0));
  const shrinkCompat = $derived(shrinkChosen.filter((r) => r.fixes_compatibility).length);
  /** Totals: also GB, and the sign is dropped (the text says more/less). */
  function fmtTotal(n: number): string {
    const a = Math.abs(n);
    if (a >= 1024 * 1024 * 1024) return `${(a / 1024 ** 3).toFixed(1)} GB`;
    if (a >= 1024 * 1024) return `${(a / 1024 ** 2).toFixed(1)} MB`;
    return `${Math.round(a / 1024)} KB`;
  }

  // ---- History ----
  let history: ArtworkSet[] = $state([]);
  let undoNote = $state("");
  async function loadHistory() {
    history = await artHistory().catch(() => []);
  }

  function refreshSettings() {
    getSettings()
      .then((s) => {
        autoApply = s.art_auto_apply;
        const off = s.art_sources_off ?? [];
        const on = (k: string) => !off.includes(k);
        const names = [
          on("local") && "this computer",
          on("itunes") && "iTunes",
          on("deezer") && "Deezer",
          on("discogs") && s.discogs_token.trim() !== "" && "Discogs",
          on("musicbrainz") && "MusicBrainz",
        ].filter(Boolean);
        lookingIn = names.length ? `Looking in: ${names.join(", ")}` : "No sources switched on (Settings → Tidy & backups)";
      })
      .catch(() => {});
  }

  const unlisteners: UnlistenFn[] = [];
  onMount(() => {
    refreshSettings();
    loadHistory();
    for (const [event, text] of [
      ["art-scan-progress", "Checking covers"],
      ["apply-progress", "Changing covers"],
    ] as const) {
      listen<{ done: number; total: number }>(event, (e) => {
        if (!progress) return;
        progress = e.payload;
        setActivityText(`${text}… ${e.payload.done} / ${e.payload.total}`, progressOf(e.payload.done, e.payload.total));
      }).then((u) => unlisteners.push(u));
    }
    listen<{ done: number; total: number }>("art-find-progress", (e) => {
      if (busy !== "find") return;
      progress = e.payload;
      setActivityText(`Looking up artwork… ${e.payload.done} of ${e.payload.total}`, progressOf(e.payload.done, e.payload.total));
    }).then((u) => unlisteners.push(u));
    listen<SourceStat[]>("art-find-stats", (e) => {
      lookupStats = e.payload;
    }).then((u) => unlisteners.push(u));
    listen<ArtMatch>("art-find-result", (e) => {
      if (busy === "find") storeMatch(e.payload);
    }).then((u) => unlisteners.push(u));
  });
  onDestroy(() => unlisteners.forEach((u) => u()));

  function storeMatch(m: ArtMatch) {
    matches[m.location] = m;
    chosen[m.location] = 0;
    const exact = m.options[0]?.confidence === "exact";
    const auto = tickMaybe && isMaybe(m);
    ticked[m.location] = exact || auto;
    if (auto) autoTicked[m.location] = true;
    else delete autoTicked[m.location];
  }

  function select(loc: string) {
    if (selected !== loc) imgSize = "";
    selected = loc;
  }
  function chooseOption(loc: string, i: number) {
    chosen[loc] = i;
    ticked[loc] = true;
    userTouched(loc);
    imgSize = "";
  }
  function openSearch(g: ArtGap) {
    select(g.location);
    searchLoc = g.location;
    sArtist = g.artist;
    sTitle = g.title;
    sAlbum = g.album;
    searchNote = "";
  }
  /** Look up one track with the typed words. Uses the return value only, so
   * the main lookup's events (ignored unless busy is "find") aren't involved. */
  async function searchOne(loc: string) {
    if (busy !== "" || searching) return;
    searching = true;
    searchNote = "";
    try {
      const res = await artFind([{ location: loc, artist: sArtist.trim(), title: sTitle.trim(), album: sAlbum.trim() }]);
      const m = res.find((r) => r.location === loc);
      if (!m) searchNote = "No result.";
      else if (m.error) searchNote = `Lookup failed: ${m.error}`;
      else if (!m.options.length) searchNote = "No match for that search. The earlier result is kept.";
      else {
        matches[loc] = m;
        chosen[loc] = 0;
        ticked[loc] = true;
        userTouched(loc);
        imgSize = "";
        selected = loc;
        searchLoc = null;
      }
    } catch (e) {
      searchNote = String(e);
    } finally {
      searching = false;
    }
  }
  function onListKey(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    if ((e.target as HTMLElement).closest("input, select, textarea, button")) return;
    if (!sorted.length) return;
    e.preventDefault();
    const cur = selected ? sorted.findIndex((g) => g.location === selected) : -1;
    const next = Math.min(sorted.length - 1, Math.max(0, cur + (e.key === "ArrowDown" ? 1 : -1)));
    select(sorted[next].location);
    if (scrollerEl) {
      const top = next * ROW_H;
      if (top < scrollerEl.scrollTop) scrollerEl.scrollTop = top;
      else if (top + ROW_H > scrollerEl.scrollTop + viewH) scrollerEl.scrollTop = top + ROW_H - viewH;
    }
  }

  // A different library: start over.
  $effect(() => {
    void source;
    gaps = null;
    matches = {};
    ticked = {};
    chosen = {};
    autoTicked = {};
    selected = null;
    searchLoc = null;
    looked = false;
    addResult = null;
    autoNote = "";
    shrinkItems = null;
    shrinkResult = null;
    error = "";
  });

  async function scan() {
    error = "";
    addResult = null;
    autoNote = "";
    matches = {};
    ticked = {};
    chosen = {};
    autoTicked = {};
    selected = null;
    searchLoc = null;
    looked = false;
    scrollTop = 0;
    busy = "scan";
    progress = { done: 0, total: 0 };
    try {
      gaps = await trackRead("Checking covers…", artScan(source));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  /** Look up every track not yet searched. Results arrive as events while
   * the call runs; Stop ends it after the current track. */
  async function findAll() {
    if (!gaps) return;
    error = "";
    autoNote = "";
    addResult = null;
    stopRequested = false;
    busy = "find";
    const todo = gaps.filter((g) => !matches[g.location]);
    progress = { done: 0, total: todo.length };
    try {
      const wanted = todo.map(({ location, artist, title, album }) => ({ location, artist, title, album }));
      const found = await track(`Looking up artwork… 0 of ${todo.length}`, artFind(wanted), stopFind);
      for (const m of found) if (!matches[m.location]) storeMatch(m);
      looked = true;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
    if (autoApply && !stopRequested && !error) await applyPicks(true);
  }

  /** The one button: list the tracks without a cover, then look them up. */
  async function findCovers() {
    refreshSettings();
    await scan();
    if (gaps && gaps.length > 0 && !error) await findAll();
  }

  /** Stop applying/shrinking after the file in progress (the same stop flag Tidy uses). */
  function stopChanging() {
    stopApply(false).catch(() => {});
  }

  function stopFind() {
    stopRequested = true;
    artFindStop().catch(() => {});
  }

  /** Put the ticked covers in. `auto`: only exact matches, no questions. */
  async function applyPicks(auto = false) {
    if (!gaps) return;
    const wanted = gaps.filter((g) => {
      const m = matches[g.location];
      if (!m || !m.options.length) return false;
      if (auto) return m.options[0].confidence === "exact";
      return ticked[g.location];
    });
    if (!wanted.length) return;
    if (!auto) {
      const ok = await ask(
        `${plural(wanted.length, "cover", "covers")} will be added to the audio files, and to Engine DJ for tracks it has. Each file is backed up first, so you can undo this below.`,
        { title: "Add covers?", kind: "warning", okLabel: "Add covers" },
      );
      if (!ok) return;
    }
    error = "";
    busy = "apply";
    progress = { done: 0, total: wanted.length };
    try {
      const picks = wanted.map((g) => {
        const m = matches[g.location];
        const o = m.options[auto ? 0 : (chosen[g.location] ?? 0)];
        return { location: g.location, display: g.display, image_url: o.image_url };
      });
      const set = await track(`Adding covers… 0 / ${picks.length}`, artApply(source, picks, "Missing artwork"), stopChanging);
      addResult = set;
      const done = new Set(set.entries.filter((e) => !e.error).map((e) => e.location));
      gaps = gaps.filter((g) => !done.has(g.location));
      if (auto) {
        const left = gaps;
        const maybe = left.filter((g) => matches[g.location]?.options.length).length;
        const none = left.length - maybe;
        autoNote = `Auto-apply added the exact matches. ${maybe} "Maybe" and ${none} "No match" ${maybe + none === 1 ? "track is" : "tracks are"} left below for you to review.`;
      }
      onchanged();
      await loadHistory();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  async function shrinkScan() {
    error = "";
    shrinkResult = null;
    sScrollTop = 0;
    busy = "shrinkscan";
    progress = { done: 0, total: 0 };
    try {
      const items = await trackRead("Checking covers…", artShrinkScan(source));
      shrinkItems = items;
      shrinkSel = Object.fromEntries(items.map((i) => [i.location, i.recommended]));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  function selectShrink(mode: "all" | "recommended" | "none") {
    for (const r of shrinkRows) shrinkSel[r.location] = mode === "all" ? true : mode === "recommended" ? r.recommended : false;
  }

  async function shrinkApply() {
    const locs = shrinkRows.filter((r) => shrinkSel[r.location]).map((r) => r.location);
    if (!locs.length) return;
    const ok = await ask(
      `${plural(locs.length, "cover", "covers")} will be made smaller inside the audio files (the music itself is not touched). Each file is backed up first, so you can undo this below.`,
      { title: "Shrink covers?", kind: "warning", okLabel: "Shrink" },
    );
    if (!ok) return;
    error = "";
    busy = "shrink";
    progress = { done: 0, total: locs.length };
    try {
      const set = await track(`Shrinking covers… 0 / ${locs.length}`, artShrinkApply(source, locs), stopChanging);
      shrinkResult = set;
      const done = new Set(set.entries.filter((e) => !e.error).map((e) => e.location));
      shrinkItems = shrinkRows.filter((r) => !done.has(r.location));
      onchanged();
      await loadHistory();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  async function undo(set: ArtworkSet) {
    const n = set.entries.filter((e) => e.snapshot && !e.error).length;
    const ok = await ask(
      `Put back the old covers of ${plural(n, "file", "files")} from "${set.label}" (${fmtDate(set.created_at)})? Files you changed since then are restored too.`,
      { title: "Undo?", kind: "warning", okLabel: "Undo" },
    );
    if (!ok) return;
    error = "";
    undoNote = "";
    busy = "undo";
    try {
      const r = await track("Undoing…", artUndo(source, set.dir));
      undoNote = `Restored ${plural(r.files_restored, "file", "files")}.`;
      if (r.engine?.error) error = `Engine DJ couldn't be updated: ${r.engine.error}`;
      if (r.failed.length) error = `${plural(r.failed.length, "file", "files")} couldn't be restored: ${r.failed.map(([f, e]) => `${f.split("/").pop()} (${e})`).join("; ")}`;
      onchanged();
      await loadHistory();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  let playlistNote = $state("");
  async function savePlaylist(set: ArtworkSet) {
    const dest = await save({
      title: "Save playlist for Rekordbox",
      defaultPath: "OpenCrate - Reload Tag (artwork).m3u8",
      filters: [{ name: "Playlist", extensions: ["m3u8"] }],
    });
    if (!dest) return;
    try {
      const n = await artExportPlaylist(set.dir, dest);
      playlistNote = `Saved ${plural(n, "track", "tracks")}.`;
    } catch (e) {
      error = String(e);
    }
  }
  const added = (s: ArtworkSet) => s.entries.filter((e) => e.snapshot && !e.error).length;
  const failures = (s: ArtworkSet) => s.entries.filter((e) => e.error);
  const name = (loc: string) => loc.split(/[\\/]/).pop() ?? loc;
  const badge = (c: string) => (c === "exact" ? "Exact" : c === "maybe" ? "Maybe" : "No match");
</script>

{#snippet outcome(set: ArtworkSet, verb: string)}
  <div class="result" class:warn={failures(set).length > 0 || set.engine?.error}>
    <strong>{verb} {plural(added(set), "cover", "covers")}.</strong>
    {#if set.engine?.error}
      <div class="engine-err"><strong>Engine DJ couldn't be updated:</strong> {set.engine.error}</div>
    {:else if set.engine && set.engine.tracks_updated > 0}
      Engine DJ updated for {plural(set.engine.tracks_updated, "track", "tracks")}.
    {/if}
    Rekordbox: select these tracks and use <em>Reload Tag</em> to show the new artwork.
    <button type="button" onclick={() => savePlaylist(set)}>Save playlist for Rekordbox…</button>
    {#if playlistNote}<span>{playlistNote}</span>{/if}
    {#if failures(set).length}
      <details>
        <summary>{plural(failures(set).length, "track", "tracks")} couldn't be changed</summary>
        <ul>{#each failures(set) as e}<li><b>{e.display}</b> — {e.error}</li>{/each}</ul>
      </details>
    {/if}
  </div>
{/snippet}

<div class="art">
  {#if error}
    <div class="error">
      <span>{error}</span>
      <button class="x" onclick={() => (error = "")} aria-label="Dismiss">×</button>
    </div>
  {/if}

  <!-- A fixed slot: starting a task must not move anything below it. -->
  <div class="run-slot">
  {#if busy && progress}
    <div class="run">
      <span>
        {#if busy === "find"}Looking up artwork… {progress.done} of {progress.total}
        {:else if busy === "apply" || busy === "shrink"}Changing covers… {progress.done} / {progress.total}
        {:else}Checking covers… {progress.done} / {progress.total}{/if}
      </span>
      <div class="bar"><div style="width: {progress.total ? (100 * progress.done) / progress.total : 0}%"></div></div>
      {#if busy === "apply" || busy === "shrink"}
        <button onclick={stopChanging} title="Finish the file in progress and stop. Covers already changed stay changed and can be undone from the list below.">Stop</button>
      {/if}
    </div>
  {/if}
  </div>

  <div class="subtabs" role="tablist" aria-label="Artwork">
    <button role="tab" aria-selected={sub === "missing"} class:on={sub === "missing"} onclick={() => showSub("missing")}>
      Missing covers{#if gaps && gaps.length}<span class="count">{gaps.length.toLocaleString()}</span>{/if}
    </button>
    <button role="tab" aria-selected={sub === "shrink"} class:on={sub === "shrink"} onclick={() => showSub("shrink")}>
      Shrink covers{#if shrinkItems && shrinkItems.length}<span class="count">{shrinkItems.length.toLocaleString()}</span>{/if}
    </button>
    <button role="tab" aria-selected={sub === "undo"} class:on={sub === "undo"} onclick={() => showSub("undo")}>
      Undo{#if history.length}<span class="count">{history.length.toLocaleString()}</span>{/if}
    </button>
  </div>

  {#if sub === "missing"}
  <section>
    <div class="row">
      <button class="primary" onclick={findCovers} disabled={busy !== "" || searching}>{gaps ? "Search again" : "Find covers"}</button>
      {#if !gaps}
        <button onclick={scan} disabled={busy !== "" || searching} title="Only list the tracks that have no cover; look them up later.">Just list them</button>
      {/if}
      {#if gaps && gaps.length > 0}
        {#if busy === "find"}
          <button onclick={stopFind}>Stop</button>
        {:else}
          {#if counts.pending > 0}
            <button onclick={() => { refreshSettings(); findAll(); }} disabled={busy !== "" || searching}>{looked ? "Look up the rest" : "Look up online"}</button>
          {/if}
          {#if lookingIn}<span class="muted">{lookingIn}</span>{/if}
          {#if lookupStats.length}
            <span class="muted" title="Each source is only asked about tracks the ones before it didn't match exactly.">
              Last lookup:
              {#each lookupStats as st, i}{i ? " · " : " "}{sourceName(st.source)} matched {st.exact}{st.maybe ? ` (+${st.maybe} maybe)` : ""} of {st.asked} asked{st.failed ? `, ${st.failed} failed` : ""}{/each}
            </span>
          {/if}
        {/if}
      {/if}
      {#if gaps && gaps.length > 0}
        <label class="chk"><input type="checkbox" checked={tickMaybe} onchange={(e) => setTickMaybe(e.currentTarget.checked)} /> Also tick uncertain (Maybe) matches</label>
      {/if}
      {#if gaps}<span class="muted">{plural(gaps.length, "track has", "tracks have")} no cover.</span>{/if}
      <span class="muted autoinfo">
        {#if autoApply}Auto-apply is on: exact matches are added without asking (change it in Settings → Tidy).
        {:else}Auto-apply is off (you can turn it on in Settings → Tidy).{/if}
      </span>
    </div>
    {#if !gaps}
      <p class="muted">Finds tracks whose audio file has no cover picture and looks them up online. Nothing is changed until you apply.</p>
    {/if}

    {#if autoNote}<div class="result">{autoNote}</div>{/if}
    {#if addResult}{@render outcome(addResult, "Added")}{/if}

    {#if gaps && gaps.length > 0}
      <p class="note">Only the album cover is changed. Titles, artists and other tags are never touched.</p>
      <div class="cols">
      <div class="listcol">
      <div class="row sortbar">
        <label>Sort by
          <select bind:value={sortKey} onchange={() => (scrollTop = 0)}>
            <option value="review">Review order</option>
            <option value="alpha">Alphabetical</option>
            <option value="date">Date added</option>
          </select>
        </label>
        <button onclick={() => (sortDesc = !sortDesc)} aria-label="Reverse the order" title="Reverse the order">{sortDesc ? "↓ Descending" : "↑ Ascending"}</button>
        <span class="muted">{counts.maybe.toLocaleString()} maybe · {counts.exact.toLocaleString()} exact · {counts.none.toLocaleString()} no match{counts.pending > 0 ? ` · ${counts.pending.toLocaleString()} not yet searched` : ""}</span>
      </div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div class="scroller" tabindex="0" role="listbox" aria-label="Tracks without a cover" bind:this={scrollerEl} bind:clientHeight={viewH} onkeydown={onListKey} onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
        <div class="spacer" style:height="{sorted.length * ROW_H}px">
          {#each sorted.slice(win.first, win.last) as g, i (g.location)}
            {@const m = matches[g.location]}
            {@const opts = m?.options ?? []}
            {@const o = opts[chosen[g.location] ?? 0]}
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
            <div class="item" class:dim={m && !opts.length} class:sel={selected === g.location} onclick={() => select(g.location)} style:top="{(win.first + i) * ROW_H}px" style:height="{ROW_H}px">
              {#if m && opts.length}
                <input type="checkbox" bind:checked={ticked[g.location]} onchange={() => userTouched(g.location)} aria-label="Add this cover" />
                <img src={imgOf(o)} alt="" loading="lazy" width="56" height="56" />
              {:else}
                <input type="checkbox" disabled aria-label="No cover to add" />
                <div class="noimg"></div>
              {/if}
              <div class="info">
                <div class="t" title={g.location}>{g.display || name(g.location)}</div>
                {#if o}
                  <div class="muted found">
                    {o.artist} - {o.title}{o.album ? ` - ${o.album}` : ""} · {sourceName(o.source)}{o.low_resolution ? " · low resolution" : ""}
                  </div>
                {:else if m}
                  <div class="muted found">{m.error ? `Lookup failed: ${m.error}` : "No match"}</div>
                {:else}
                  <div class="muted found">{g.album || "Not looked up yet"}</div>
                {/if}
                {#if opts.length > 1}
                  <select bind:value={chosen[g.location]} onchange={() => { ticked[g.location] = true; userTouched(g.location); imgSize = ""; }} aria-label="Choose another cover">
                    {#each opts as op, i}<option value={i}>{op.artist} - {op.title}{op.album ? ` - ${op.album}` : ""} ({sourceName(op.source)}{op.low_resolution ? ", low resolution" : ""}, {badge(op.confidence)})</option>{/each}
                  </select>
                {/if}
              </div>
              {#if o}<span class="badge {o.confidence}">{badge(o.confidence)}</span>{/if}
              <button type="button" class="link" onclick={(e) => { e.stopPropagation(); openSearch(g); }} disabled={busy !== ""}>Search for…</button>
            </div>
          {/each}
        </div>
      </div>
      {#if tickedCount > 0 || looked}
        <div class="row shrink-row">
          <button class="action-btn" onclick={() => applyPicks(false)} disabled={busy !== "" || tickedCount === 0}>Apply {tickedCount.toLocaleString()} {tickedCount === 1 ? "cover" : "covers"}</button>
          <span class="muted">Exact matches are ticked; check "Maybe" ones before adding them.</span>
        </div>
      {/if}
      </div>
      <aside class="panel" aria-label="Cover preview">
        {#if selGap}
          <div class="mine"><span class="muted">Your track</span><strong>{selGap.display || name(selGap.location)}</strong>{#if selGap.album}<span class="muted">{selGap.album}</span>{/if}</div>
          {#if selOpt}
            <div class="frame">
              {#key imgOf(selOpt)}
                <img src={imgOf(selOpt)} alt="Cover found"  onload={(e) => { const i = e.currentTarget as HTMLImageElement; imgSize = `${i.naturalWidth} × ${i.naturalHeight} px`; }} />
              {/key}
            </div>
            <div class="cap">
              <div><strong>{selOpt.artist} - {selOpt.title}</strong></div>
              {#if selOpt.album}<div>{selOpt.album}</div>{/if}
              {#if selOpt.label}<div class="muted">{selOpt.label}</div>{/if}
              <div class="muted">{sourceName(selOpt.source)} · <span class="badge {selOpt.confidence}">{badge(selOpt.confidence)}</span>{#if imgSize} · {imgSize}{/if}{#if selOpt.low_resolution} · low resolution (small copy){/if}</div>
            </div>
            {#if (selMatch?.options.length ?? 0) > 1}
              <div class="thumbs">
                {#each selMatch?.options ?? [] as op, i}
                  <button type="button" class="thumb" class:on={(chosen[selGap.location] ?? 0) === i} onclick={() => chooseOption(selGap.location, i)} title="{op.artist} - {op.title} ({sourceName(op.source)}{op.low_resolution ? ", low resolution" : ""}, {badge(op.confidence)})">
                    <img src={imgOf(op)} alt="Option {i + 1}" loading="lazy" />
                  </button>
                {/each}
              </div>
            {/if}
          {:else}
            <p class="muted">{selMatch ? (selMatch.error ? `Lookup failed: ${selMatch.error}` : "No cover found for this track.") : "Not looked up yet."}</p>
          {/if}
          {#if searchLoc === selGap.location}
            <form class="sform" onsubmit={(e) => { e.preventDefault(); searchOne(selGap.location); }}>
              <label>Artist <input bind:value={sArtist} /></label>
              <label>Title <input bind:value={sTitle} /></label>
              <label>Album (optional) <input bind:value={sAlbum} /></label>
              <div class="row">
                <button class="primary" type="submit" disabled={searching || busy !== "" || !(sArtist.trim() || sTitle.trim())}>{searching ? "Searching…" : "Search"}</button>
                <button type="button" onclick={() => (searchLoc = null)}>Cancel</button>
              </div>
              {#if searchNote}<div class="muted">{searchNote}</div>{/if}
              <small class="muted">Use this when the track has its own name online (e.g. a bootleg): search for the original, pick its cover; your track's title stays as it is.</small>
            </form>
          {:else}
            <button type="button" class="link" onclick={() => openSearch(selGap)} disabled={busy !== ""}>Search for…</button>
          {/if}
        {:else}
          <p class="muted">Click a track to see its cover here.</p>
        {/if}
      </aside>
      </div>
    {:else if gaps}
      <p class="muted">Every track has a cover.</p>
    {/if}
  </section>

  {/if}

  {#if sub === "shrink"}
  <section>
    <div class="row">
      <button class="primary" onclick={shrinkScan} disabled={busy !== ""}>{shrinkItems ? "Check again" : "Check covers"}</button>
      {#if shrinkItems && shrinkItems.length > 0}<span class="muted">{plural(shrinkItems.length, "cover", "covers")} could be changed; {recommendedCount.toLocaleString()} {recommendedCount === 1 ? "is" : "are"} worth shrinking (they get smaller or players can't show them). The rest are listed but not ticked.</span>{/if}
    </div>
    {#if !shrinkItems}
      <p class="muted">Big covers can make players slow or fail to load a track. This makes them smaller (the music is not touched).</p>
    {/if}
    {#if shrinkResult}{@render outcome(shrinkResult, "Shrunk")}{/if}
    {#if shrinkItems && shrinkItems.length > 0}
      <div class="row">
        <button onclick={() => selectShrink("all")}>Select all</button>
        <button onclick={() => selectShrink("recommended")}>Select recommended</button>
        <button onclick={() => selectShrink("none")}>Select none</button>
      </div>
      <div class="shead"><span></span><span>Track</span><span>Why</span><span>Before</span><span>After</span></div>
      <div class="scroller" bind:clientHeight={sViewH} onscroll={(e) => (sScrollTop = e.currentTarget.scrollTop)}>
        <div class="spacer" style:height="{shrinkRows.length * SROW_H}px">
          {#each shrinkRows.slice(sWin.first, sWin.last) as r, i (r.location)}
            <div class="srow" class:bigger={r.after_bytes >= r.before_bytes} class:smaller={saving(r) > 0.02} style:top="{(sWin.first + i) * SROW_H}px" style:height="{SROW_H}px">
              <input type="checkbox" bind:checked={shrinkSel[r.location]} aria-label="Shrink this cover" />
              <span class="t" title={r.location}>{r.display || name(r.location)}</span>
              <span class="t" title={REASONS[r.reason] ?? r.reason}>{REASONS[r.reason] ?? r.reason}</span>
              <span class="t cell">{r.before}</span>
              <span class="t cell after">{r.after}{r.after_bytes >= r.before_bytes ? " (bigger)" : ""}{#if saving(r) > 0.02} <b class="save">−{Math.round(saving(r) * 100)}%</b>{/if}</span>
            </div>
          {/each}
        </div>
      </div>
      <div class="row shrink-row">
        <button class="action-btn" onclick={shrinkApply} disabled={busy !== "" || shrinkCount === 0}>Shrink {shrinkCount.toLocaleString()} {shrinkCount === 1 ? "cover" : "covers"}</button>
        {#if shrinkCount > 0}
          <span class="shrink-sum">
            {#if shrinkSaved >= 0}Frees up <b class="save">{fmtTotal(shrinkSaved)}</b>{:else}Uses <b>{fmtTotal(shrinkSaved)}</b> more{/if}
            {#if shrinkCompat > 0}
              · <b class="save">{plural(shrinkCompat, "cover", "covers")}</b> will now show on every player
            {/if}
          </span>
        {/if}
      </div>
    {:else if shrinkItems}
      <p class="muted">No cover needs shrinking.</p>
    {/if}
  </section>

  {/if}

  {#if sub === "undo"}
  <section class="narrow">
    {#if undoNote}<div class="result">{undoNote}</div>{/if}
    {#if history.length === 0}
      <p class="muted">Nothing to undo yet. Cover changes made here show up in this list.</p>
    {:else}
      <ul class="history">
        {#each history as s (s.dir)}
          <li>
            <span class="what"><strong>{s.label}</strong> · {fmtDate(s.created_at)} · {plural(added(s), "cover", "covers")}</span>
            {#if s.undone_at}
              <span class="muted">Undone {fmtDate(s.undone_at)}</span>
            {:else}
              <button onclick={() => undo(s)} disabled={busy !== ""}>Undo</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
  {/if}
</div>

<style>
  .art {
    display: flex;
    flex-direction: column;
    gap: 24px;
    max-width: 1400px;
    font-size: 13px;
  }
  .narrow {
    max-width: 900px;
  }
  .note {
    margin: 0;
  }
  .chk {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(280px, 2fr);
    gap: 16px;
    align-items: start;
  }
  .listcol {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  @media (max-width: 1000px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .panel {
    position: sticky;
    top: 8px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    min-width: 0;
  }
  .mine {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .frame {
    align-self: center;
    max-width: 100%;
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow: hidden;
    line-height: 0;
    background: repeating-conic-gradient(var(--border) 0 25%, transparent 0 50%) 0 0 / 16px 16px;
  }
  .frame img {
    display: block;
    max-width: min(100%, 420px);
    max-height: 420px;
    object-fit: contain;
  }
  .cap {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .thumbs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .thumb {
    padding: 0;
    width: 52px;
    height: 52px;
    border: 2px solid var(--border);
    border-radius: 4px;
    overflow: hidden;
    cursor: pointer;
    background: none;
  }
  .thumb.on {
    border-color: var(--accent);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .sform {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .sform label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12px;
  }
  .sform input {
    font: inherit;
  }
  .link {
    align-self: flex-start;
    flex: none;
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font-size: 12px;
    cursor: pointer;
    text-decoration: underline;
  }
  .link:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .item {
    cursor: pointer;
  }
  .item.sel {
    background: var(--border);
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }
  .muted {
    color: var(--muted);
  }
  p.muted {
    margin: 0;
  }
  .autoinfo {
    font-size: 12px;
  }
  .error {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 12px;
    border-radius: 6px;
    background: var(--danger-bg);
    color: var(--danger);
  }
  .x {
    background: none;
    border: none;
    color: inherit;
    font-size: 16px;
    cursor: pointer;
    align-self: flex-start;
  }
  .run {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .bar {
    height: 4px;
    background: var(--border);
    border-radius: 2px;
    overflow: hidden;
    max-width: 420px;
  }
  .shrink-row {
    align-items: center;
    gap: 14px;
  }
  .run-slot {
    min-height: 44px;
  }
  .subtabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border);
  }
  .subtabs button {
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    color: var(--muted);
    font: inherit;
    padding: 8px 14px;
    cursor: pointer;
  }
  .subtabs button.on {
    color: var(--text);
    border-bottom-color: var(--accent);
    font-weight: 600;
  }
  .subtabs .count {
    margin-left: 6px;
    font-size: 11px;
    background: var(--accent-bg);
    color: var(--text);
    border-radius: 9px;
    padding: 0 7px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 4px;
    padding: 9px 18px;
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .action-btn {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 4px;
    padding: 11px 22px;
    font: inherit;
    font-size: 15px;
    font-weight: 600;
    cursor: pointer;
  }
  .action-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .shrink-sum {
    font-size: 14px;
  }
  .bar > div {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s;
  }
  .result {
    padding: 8px 12px;
    border-radius: 6px;
    background: var(--ok-bg);
    line-height: 1.5;
  }
  .result.warn {
    background: var(--warn-bg);
  }
  .engine-err {
    color: var(--danger);
    margin: 4px 0;
  }
  .result ul {
    margin: 4px 0;
    padding-left: 20px;
    max-height: 160px;
    overflow-y: auto;
  }
  .scroller {
    height: max(320px, calc(100vh - 380px));
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .spacer {
    position: relative;
  }
  .item,
  .srow {
    position: absolute;
    left: 0;
    right: 0;
    box-sizing: border-box;
    border-bottom: 1px solid var(--border);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 10px;
  }
  .srow,
  .shead {
    display: grid;
    grid-template-columns: 24px minmax(0, 1fr) minmax(0, 0.7fr) 290px 340px;
    align-items: center;
    gap: 8px;
    padding: 0 10px;
  }
  .shead {
    font-weight: 600;
    font-size: 12px;
    color: var(--muted);
  }
  .srow > .cell {
    white-space: nowrap;
    overflow: visible;
    text-overflow: clip;
  }
  .srow.bigger > :nth-child(5) {
    color: var(--warn-text);
  }
  .srow.smaller > :nth-child(5) {
    color: var(--ok);
  }
  .save {
    font-weight: 600;
  }
  .sortbar select,
  .sortbar button {
    font: inherit;
  }
  .item.dim {
    opacity: 0.55;
  }
  .item img,
  .noimg {
    width: 56px;
    height: 56px;
    flex: none;
    border-radius: 4px;
    object-fit: cover;
    background: var(--border);
  }
  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .t,
  .found {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .info select {
    max-width: 100%;
    font: inherit;
    font-size: 12px;
  }
  .badge {
    flex: none;
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 10px;
    background: var(--border);
  }
  .badge.exact {
    background: var(--ok-bg);
    color: var(--ok);
  }
  .badge.maybe {
    background: var(--warn-bg);
    color: var(--warn-text);
  }
  .history {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .history li {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
</style>
