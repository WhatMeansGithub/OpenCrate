<script lang="ts">
  // Tidy → Artwork: add missing covers from online lookups, shrink oversized
  // covers, undo either. Scan → pick → apply, like the other Tidy sections.
  import { onDestroy, onMount } from "svelte";
  import { ask, save } from "@tauri-apps/plugin-dialog";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getSettings, type SourceSpec } from "$lib/api";
  import { progressOf, setActivityText, track } from "$lib/status.svelte";
  import {
    artApply,
    artExportPlaylist,
    artFind,
    artHistory,
    artScan,
    artShrinkApply,
    artShrinkScan,
    artUndo,
    type ArtGap,
    type ArtMatch,
    type ArtworkSet,
    type ShrinkItem,
  } from "./api";

  interface Props {
    source: SourceSpec;
    /** Called after files/Engine changed, so imported libraries refresh. */
    onchanged: () => void;
  }
  let { source, onchanged }: Props = $props();

  const PAGE = 50;
  const CHUNK = 20;
  const plural = (n: number, one: string, many: string) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
  const fmtDate = (s: number) => new Date(s * 1000).toLocaleString();

  let autoApply = $state(false);
  let error = $state("");
  let busy = $state<"" | "scan" | "find" | "apply" | "shrinkscan" | "shrink" | "undo">("");
  let progress = $state<{ done: number; total: number } | null>(null);

  // ---- Missing artwork ----
  let gaps: ArtGap[] | null = $state(null);
  let matches: Record<string, ArtMatch> = $state({});
  let ticked: Record<string, boolean> = $state({});
  let chosen: Record<string, number> = $state({});
  let page = $state(0);
  let stopRequested = false;
  let looked = $state(false);
  let addResult: ArtworkSet | null = $state(null);
  let autoNote = $state("");

  const rows: ArtGap[] = $derived(gaps ?? []);
  const pageRows = $derived(rows.slice(page * PAGE, (page + 1) * PAGE));
  const pages = $derived(Math.max(1, Math.ceil(rows.length / PAGE)));
  const hasOptions = (loc: string) => (matches[loc]?.options.length ?? 0) > 0;
  const tickedCount = $derived(rows.filter((g) => ticked[g.location] && hasOptions(g.location)).length);

  // ---- Shrink ----
  let shrinkItems: ShrinkItem[] | null = $state(null);
  let shrinkSel: Record<string, boolean> = $state({});
  let shrinkPage = $state(0);
  let shrinkResult: ArtworkSet | null = $state(null);
  const shrinkRows: ShrinkItem[] = $derived(shrinkItems ?? []);
  const shrinkPageRows = $derived(shrinkRows.slice(shrinkPage * PAGE, (shrinkPage + 1) * PAGE));
  const shrinkPages = $derived(Math.max(1, Math.ceil(shrinkRows.length / PAGE)));
  const shrinkCount = $derived(shrinkRows.filter((r) => shrinkSel[r.location]).length);

  // ---- History ----
  let history: ArtworkSet[] = $state([]);
  let undoNote = $state("");
  async function loadHistory() {
    history = await artHistory().catch(() => []);
  }

  const unlisteners: UnlistenFn[] = [];
  onMount(() => {
    getSettings()
      .then((s) => (autoApply = s.art_auto_apply))
      .catch(() => {});
    loadHistory();
    for (const [event, label] of [
      ["art-scan-progress", "Checking covers"],
      ["art-find-progress", "Looking up covers"],
      ["apply-progress", "Changing covers"],
    ] as const) {
      listen<{ done: number; total: number }>(event, (e) => {
        // Lookup progress is tracked per chunk in findAll(); ignore its events.
        if (event === "art-find-progress" || !progress) return;
        progress = e.payload;
        setActivityText(`${label}… ${e.payload.done} / ${e.payload.total}`, progressOf(e.payload.done, e.payload.total));
      }).then((u) => unlisteners.push(u));
    }
  });
  onDestroy(() => unlisteners.forEach((u) => u()));

  // A different library: start over.
  $effect(() => {
    void source;
    gaps = null;
    matches = {};
    ticked = {};
    chosen = {};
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
    looked = false;
    page = 0;
    busy = "scan";
    progress = { done: 0, total: 0 };
    try {
      gaps = await track("Checking covers…", artScan(source));
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  /** Look up every track without a cover, 20 at a time, so Stop works. */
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
      for (let i = 0; i < todo.length && !stopRequested; i += CHUNK) {
        const chunk = todo.slice(i, i + CHUNK);
        const found = await artFind(chunk.map(({ location, artist, title, album }) => ({ location, artist, title, album })));
        for (const m of found) {
          matches[m.location] = m;
          chosen[m.location] = 0;
          ticked[m.location] = m.options[0]?.confidence === "exact";
        }
        progress = { done: Math.min(i + CHUNK, todo.length), total: todo.length };
        setActivityText(`Looking up covers… ${progress.done} / ${progress.total}`, progressOf(progress.done, progress.total));
      }
      looked = true;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
    if (autoApply && !stopRequested && !error) await applyPicks(true);
  }

  function stopFind() {
    stopRequested = true;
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
      const set = await track(`Adding covers… 0 / ${picks.length}`, artApply(source, picks, "Missing artwork"));
      addResult = set;
      const done = new Set(set.entries.filter((e) => !e.error).map((e) => e.location));
      gaps = gaps.filter((g) => !done.has(g.location));
      if (page >= Math.ceil(gaps.length / PAGE)) page = Math.max(0, Math.ceil(gaps.length / PAGE) - 1);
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
    shrinkPage = 0;
    busy = "shrinkscan";
    progress = { done: 0, total: 0 };
    try {
      const items = await track("Checking covers…", artShrinkScan(source));
      shrinkItems = items;
      shrinkSel = Object.fromEntries(items.map((i) => [i.location, true]));
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  function selectAllShrink(on: boolean) {
    for (const r of shrinkRows) shrinkSel[r.location] = on;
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
      const set = await track(`Shrinking covers… 0 / ${locs.length}`, artShrinkApply(source, locs));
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

  {#if busy && progress}
    <div class="run">
      <span>
        {#if busy === "find"}Looking up covers… {progress.done} / {progress.total}
        {:else if busy === "apply" || busy === "shrink"}Changing covers… {progress.done} / {progress.total}
        {:else}Checking covers… {progress.done} / {progress.total}{/if}
      </span>
      <div class="bar"><div style="width: {progress.total ? (100 * progress.done) / progress.total : 0}%"></div></div>
    </div>
  {/if}

  <section>
    <h3>Missing artwork</h3>
    <div class="row">
      <button class="primary" onclick={scan} disabled={busy !== ""}>{gaps ? "Check again" : "Find missing artwork"}</button>
      {#if gaps && gaps.length > 0}
        {#if busy === "find"}
          <button onclick={stopFind}>Stop</button>
        {:else}
          <button onclick={findAll} disabled={busy !== ""}>{looked ? "Look up the rest" : "Look up online"}</button>
        {/if}
      {/if}
      {#if gaps}<span class="muted">{plural(gaps.length, "track has", "tracks have")} no cover.</span>{/if}
      <span class="muted autoinfo">
        {#if autoApply}Auto-apply is on: exact matches are added without asking (change it in Settings → Tidy).
        {:else}Auto-apply is off (you can turn it on in Settings → Tidy).{/if}
      </span>
    </div>
    {#if !gaps}
      <p class="muted">Finds tracks whose audio file has no cover picture, then looks them up online. Nothing is changed until you apply.</p>
    {/if}

    {#if autoNote}<div class="result">{autoNote}</div>{/if}
    {#if addResult}{@render outcome(addResult, "Added")}{/if}

    {#if gaps && gaps.length > 0}
      <div class="list">
        {#each pageRows as g (g.location)}
          {@const m = matches[g.location]}
          {@const opts = m?.options ?? []}
          {@const o = opts[chosen[g.location] ?? 0]}
          <div class="item" class:dim={looked && m && !opts.length}>
            {#if m && opts.length}
              <input type="checkbox" bind:checked={ticked[g.location]} aria-label="Add this cover" />
              <img src={o.image_url} alt="" loading="lazy" width="56" height="56" />
            {:else}
              <input type="checkbox" disabled aria-label="No cover to add" />
              <div class="noimg"></div>
            {/if}
            <div class="info">
              <div class="t" title={g.location}>{g.display || name(g.location)}</div>
              {#if o}
                <div class="muted found">
                  {o.artist} - {o.title}{o.album ? ` - ${o.album}` : ""} · {o.source}
                </div>
              {:else if m}
                <div class="muted found">{m.error ? `Lookup failed: ${m.error}` : "No match"}</div>
              {:else}
                <div class="muted found">{g.album || "Not looked up yet"}</div>
              {/if}
              {#if opts.length > 1}
                <select bind:value={chosen[g.location]} onchange={() => (ticked[g.location] = true)} aria-label="Choose another cover">
                  {#each opts as op, i}<option value={i}>{op.artist} - {op.title}{op.album ? ` - ${op.album}` : ""} ({op.source}, {badge(op.confidence)})</option>{/each}
                </select>
              {/if}
            </div>
            {#if o}<span class="badge {o.confidence}">{badge(o.confidence)}</span>{/if}
          </div>
        {/each}
      </div>
      {#if pages > 1}
        <div class="pager">
          <button onclick={() => (page = Math.max(0, page - 1))} disabled={page === 0}>Previous</button>
          <span class="muted">Page {page + 1} of {pages}</span>
          <button onclick={() => (page = Math.min(pages - 1, page + 1))} disabled={page >= pages - 1}>Next</button>
        </div>
      {/if}
      {#if looked}
        <div class="row">
          <button class="primary" onclick={() => applyPicks(false)} disabled={busy !== "" || tickedCount === 0}>Apply {tickedCount.toLocaleString()} {tickedCount === 1 ? "cover" : "covers"}</button>
          <span class="muted">Exact matches are ticked; check "Maybe" ones before adding them.</span>
        </div>
      {/if}
    {:else if gaps}
      <p class="muted">Every track has a cover.</p>
    {/if}
  </section>

  <section>
    <h3>Shrink artwork</h3>
    <div class="row">
      <button class="primary" onclick={shrinkScan} disabled={busy !== ""}>{shrinkItems ? "Check again" : "Check covers"}</button>
      {#if shrinkItems}<span class="muted">{plural(shrinkItems.length, "cover is", "covers are")} larger than players need.</span>{/if}
    </div>
    {#if !shrinkItems}
      <p class="muted">Big covers can make players slow or fail to load a track. This makes them smaller (the music is not touched).</p>
    {/if}
    {#if shrinkResult}{@render outcome(shrinkResult, "Shrunk")}{/if}
    {#if shrinkItems && shrinkItems.length > 0}
      <label class="all"><input type="checkbox" checked={shrinkCount === shrinkRows.length} onchange={(e) => selectAllShrink(e.currentTarget.checked)} /> Select all</label>
      <table>
        <thead><tr><th></th><th>Track</th><th>Before</th><th>After</th></tr></thead>
        <tbody>
          {#each shrinkPageRows as r (r.location)}
            <tr>
              <td><input type="checkbox" bind:checked={shrinkSel[r.location]} aria-label="Shrink this cover" /></td>
              <td title={r.location}>{r.display || name(r.location)}</td>
              <td>{r.before}</td>
              <td>{r.after}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if shrinkPages > 1}
        <div class="pager">
          <button onclick={() => (shrinkPage = Math.max(0, shrinkPage - 1))} disabled={shrinkPage === 0}>Previous</button>
          <span class="muted">Page {shrinkPage + 1} of {shrinkPages}</span>
          <button onclick={() => (shrinkPage = Math.min(shrinkPages - 1, shrinkPage + 1))} disabled={shrinkPage >= shrinkPages - 1}>Next</button>
        </div>
      {/if}
      <div class="row">
        <button class="primary" onclick={shrinkApply} disabled={busy !== "" || shrinkCount === 0}>Shrink {shrinkCount.toLocaleString()} {shrinkCount === 1 ? "cover" : "covers"}</button>
      </div>
    {:else if shrinkItems}
      <p class="muted">No cover needs shrinking.</p>
    {/if}
  </section>

  <section>
    <h3>Undo</h3>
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
</div>

<style>
  .art {
    display: flex;
    flex-direction: column;
    gap: 24px;
    max-width: 900px;
    font-size: 13px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 14px;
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
  .list {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--border);
  }
  .item:last-child {
    border-bottom: none;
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
  .pager {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  table {
    border-collapse: collapse;
    width: 100%;
  }
  th,
  td {
    text-align: left;
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
  }
  .all {
    display: inline-flex;
    align-items: center;
    gap: 6px;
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
