<script lang="ts">
  // Convert: scan the library (or playlists), then convert what fits.
  // Originals are never touched; each new file is added next to its original.
  import { onDestroy, onMount, untrack } from "svelte";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { listPlaylists, listSources, type PlaylistRow, type Source } from "$lib/api";
  import type { TabProps } from "$lib/features/types";
  import { progressOf, setActivityText, track } from "$lib/status.svelte";
  import {
    convertCancel, convertRun, convertScan, convertSettings, convertStatus, FORMATS, onConvertProgress, onScanProgress,
    switchHistory, switchUndo,
    type Candidate, type ConvertProgress, type Format, type LibSummary, type ResultRow, type ScanProgress, type ScanResult, type SwitchSummary,
  } from "./api";

  let { ctx }: TabProps = $props();

  const ROW_H = 28;
  const VIEW_H = 340;

  let installed = $state<boolean | null>(null);
  let format = $state<Format>("flac");
  let switchOn = $state(true);
  let sources = $state<Source[]>([]);
  let sourceId = $state<number | null>(null);
  let playlists = $state<PlaylistRow[]>([]);
  let chosen = $state(new Set<number>());
  let wholeSource = $state(true);
  let scanning = $state(false);
  let scanProgress = $state<ScanProgress | null>(null);
  let scan = $state<ScanResult | null>(null);
  let running = $state(false);
  let progress = $state<ConvertProgress | null>(null);
  let results = $state<ResultRow[]>([]);
  let wasCancelled = $state(false);
  let error = $state("");
  let rekordboxFound = $state(false);
  let engineFound = $state(false);
  let lastSwitch = $state<SwitchSummary | null>(null);
  let history = $state<SwitchSummary[]>([]);
  let undoing = $state<string | null>(null);
  let scrollTop = $state(0);
  let unlisten: UnlistenFn[] = [];

  const busy = $derived(scanning || running);
  const cands = $derived(scan?.candidates ?? []);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - 5));
  const visible = $derived(cands.slice(first, first + Math.ceil(VIEW_H / ROW_H) + 10));
  const byFormat = $derived.by(() => {
    const m = new Map<string, { count: number; bytes: number }>();
    for (const c of cands) {
      const k = c.source_format ? c.source_format.toUpperCase() : "?";
      const e = m.get(k) ?? { count: 0, bytes: 0 };
      e.count++;
      e.bytes += c.size_bytes;
      m.set(k, e);
    }
    return [...m.entries()];
  });
  const byId = $derived(new Map(cands.map((r) => [r.track_id, r])));
  const folderless = $derived(playlists.filter((p) => !p.is_folder));
  // Folder structure: children by parent, in the library's order.
  const children = $derived.by(() => {
    const m = new Map<number | null, PlaylistRow[]>();
    for (const p of [...playlists].sort((a, b) => a.position - b.position)) {
      const key = p.parent_id;
      const list = m.get(key);
      if (list) list.push(p);
      else m.set(key, [p]);
    }
    return m;
  });
  const roots = $derived(children.get(null) ?? []);
  let collapsed = $state(new Set<number>());
  /** Every playlist (not folder) at or below a node. */
  function leaves(p: PlaylistRow): number[] {
    if (!p.is_folder) return [p.id];
    return (children.get(p.id) ?? []).flatMap(leaves);
  }
  function checkState(p: PlaylistRow): "all" | "some" | "none" {
    const ids = leaves(p);
    const n = ids.filter((i) => chosen.has(i)).length;
    return n === 0 ? "none" : n === ids.length ? "all" : "some";
  }
  function toggleNode(p: PlaylistRow) {
    const ids = leaves(p);
    const n = new Set(chosen);
    if (checkState(p) === "all") ids.forEach((i) => n.delete(i));
    else ids.forEach((i) => n.add(i));
    chosen = n;
  }
  function toggleFold(id: number) {
    const n = new Set(collapsed);
    if (!n.delete(id)) n.add(id);
    collapsed = n;
  }
  function indeterminate(node: HTMLInputElement, on: boolean) {
    node.indeterminate = on;
    return { update: (v: boolean) => (node.indeterminate = v) };
  }

  onMount(async () => {
    try {
      const s = await convertStatus();
      installed = s.installed;
      rekordboxFound = s.rekordbox_found;
      engineFound = s.engine_found;
      const c = await convertSettings();
      format = c.format;
      switchOn = c.switch_libraries;
      sources = (await listSources()).filter((x) => x.kind !== "rekordbox_xml");
    } catch (e) {
      error = String(e);
    }
    void loadHistory();
    unlisten = [
      await onConvertProgress((p) => {
        progress = p;
        if (running) setActivityText(`Converting ${p.done} of ${p.total}${p.current ? `: ${p.current}` : ""}`, progressOf(p.done, p.total));
      }),
      await onScanProgress((p) => {
        scanProgress = p;
        if (scanning) setActivityText(`Scanning ${p.done} of ${p.total}`, progressOf(p.done, p.total));
      }),
    ];
  });
  onDestroy(() => unlisten.forEach((u) => u()));

  // Playlists of the chosen source.
  $effect(() => {
    const id = sourceId;
    chosen = new Set();
    wholeSource = true;
    playlists = [];
    if (id !== null) listPlaylists(id).then((p) => { if (id === sourceId) { playlists = p; collapsed = new Set(p.filter((x) => x.is_folder).map((x) => x.id)); } }).catch((e) => (error = String(e)));
  });

  // A new scope or format makes an old scan stale.
  $effect(() => {
    void sourceId; void format; void wholeSource; void chosen;
    // `busy` is read untracked: the scan finishing must not clear its own result.
    if (!untrack(() => busy)) scan = null;
  });

  async function loadHistory() {
    try {
      history = await switchHistory();
    } catch (e) {
      error = String(e);
    }
  }

  async function refreshAll() {
    window.dispatchEvent(new Event("krate:tracks-changed"));
    await ctx.refreshLibraries();
  }

  async function undo(id: string) {
    if (undoing) return;
    undoing = id;
    error = "";
    try {
      const s = await switchUndo(id);
      if (lastSwitch?.id === id) lastSwitch = s;
      await refreshAll();
    } catch (e) {
      error = String(e);
    } finally {
      undoing = null;
      await loadHistory();
    }
  }

  const when = (t: number) => new Date(t < 1e12 ? t * 1000 : t).toLocaleString();
  const size = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`);

  async function doScan() {
    if (busy) return;
    scanning = true;
    error = "";
    results = [];
    lastSwitch = null;
    scan = null;
    scanProgress = null;
    try {
      const ids = !wholeSource && sourceId !== null ? [...chosen] : [];
      const r = await track("Scanning library…", convertScan({ source_id: sourceId, playlist_ids: ids }, format), () => void convertCancel());
      scan = r;
      scrollTop = 0;
    } catch (e) {
      error = String(e);
    } finally {
      scanning = false;
      scanProgress = null;
    }
  }

  async function run() {
    if (!cands.length || busy) return;
    const list = cands.map((c) => c.track_id);
    running = true;
    error = "";
    results = [];
    lastSwitch = null;
    progress = { done: 0, total: list.length, current: "" };
    try {
      const r = await track(`Converting 0 of ${list.length}…`, convertRun(list, format, switchOn), () => void convertCancel());
      results = r.rows;
      lastSwitch = r.switch;
      wasCancelled = r.cancelled;
      scan = null;
      await refreshAll();
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
      progress = null;
      void loadHistory();
    }
  }

  function togglePl(id: number) {
    const n = new Set(chosen);
    if (!n.delete(id)) n.add(id);
    chosen = n;
  }

  function pickAll(on: boolean) {
    chosen = on ? new Set(folderless.map((p) => p.id)) : new Set();
  }

  const bitrate = (k: number | null) => (k ? `${k} kbps` : "");
  const fmt = (f: Format | null) => (f ? f.toUpperCase() : "?");
  const label = (id: number) => {
    const r: Candidate | undefined = byId.get(id);
    return r ? `${r.artist ? r.artist + " – " : ""}${r.title}` : `Track ${id}`;
  };
  const libNames = $derived(["OpenCrate", ...(rekordboxFound ? ["Rekordbox"] : []), ...(engineFound ? ["Engine DJ"] : [])]);
  const libList = $derived(libNames.length > 1 ? libNames.slice(0, -1).join(", ") + " and " + libNames[libNames.length - 1] : libNames[0]);
  const outcomes = (s: SwitchSummary): [string, LibSummary][] =>
    ([["OpenCrate", s.own], ["Rekordbox", s.rekordbox], ["Engine DJ", s.engine]] as [string, LibSummary | null][]).filter(
      (x): x is [string, LibSummary] => x[1] !== null,
    );
  const okCount = $derived(results.filter((r) => r.ok).length);
</script>

<div class="convert">
  {#if installed === null && !error}
    <p class="muted">Loading…</p>
  {:else if installed === false}
    <p class="note">OpenCrate's audio converter (FFmpeg) is missing from this installation. Reinstalling OpenCrate puts it back.</p>
  {:else}
    <p class="note">
      Scan your library or some playlists to see what can be converted, then convert it. Originals are kept: each new
      file is added next to its original. Converting never upconverts: a lossy track (MP3, AAC) can't become lossless or
      a higher bitrate. To convert a few tracks right away, select them in the Library and use "Convert to …".
    </p>
    <div class="bar">
      <label>
        Look in
        <select bind:value={sourceId} disabled={busy}>
          <option value={null}>Whole library (all sources)</option>
          {#each sources as s (s.id)}<option value={s.id}>{s.name} ({s.track_count})</option>{/each}
        </select>
      </label>
      <label>
        Convert to
        <select bind:value={format} disabled={busy}>
          {#each FORMATS as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
        </select>
      </label>
    </div>
    {#if sourceId !== null && folderless.length}
      <div class="scope">
        <label><input type="radio" checked={wholeSource} disabled={busy} onchange={() => (wholeSource = true)} /> Whole source</label>
        <label><input type="radio" checked={!wholeSource} disabled={busy} onchange={() => (wholeSource = false)} /> Chosen playlists ({chosen.size})</label>
        {#if !wholeSource}
          <span class="muted">
            <button class="link" disabled={busy} onclick={() => pickAll(true)}>Select all</button> ·
            <button class="link" disabled={busy} onclick={() => pickAll(false)}>Select none</button>
          </span>
          <div class="pls">
            {#each roots as p (p.id)}
              <div class="top">{@render node(p, 0)}</div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
    <div class="actions">
      <button class="apply" disabled={busy || (!wholeSource && sourceId !== null && !chosen.size)} onclick={doScan}>{scanning ? "Scanning…" : "Scan"}</button>
      {#if scanning}
        <button onclick={() => void convertCancel()}>Cancel</button>
        {#if scanProgress}
          <progress value={scanProgress.done} max={Math.max(1, scanProgress.total)}></progress>
          <span class="muted">{scanProgress.done} of {scanProgress.total}</span>
        {/if}
      {/if}
    </div>

    {#if scan}
      <h3>Found{scan.cancelled ? " (scan cancelled: partial)" : ""}</h3>
      <p>
        Scanned {scan.scanned} tracks: <b>{cands.length}</b> can be converted ({size(scan.total_bytes)}){#if scan.already_target_format}, {scan.already_target_format} already {format.toUpperCase()}{/if}{#if scan.missing}, {scan.missing} missing files{/if}.
      </p>
      {#if byFormat.length}
        <ul class="results">
          {#each byFormat as [name, g] (name)}
            <li><strong style="width:70px">{name}</strong><span>{g.count} file{g.count === 1 ? "" : "s"}, {size(g.bytes)}</span></li>
          {/each}
        </ul>
      {/if}
      {#if scan.refused.length}
        <h4>Not converted</h4>
        <ul class="results">
          {#each scan.refused as r (r.reason)}<li><span style="width:50px">{r.count}</span><span class="muted">{r.reason}</span></li>{/each}
        </ul>
      {/if}

      {#if cands.length}
        <div class="table" style="height:{Math.min(VIEW_H, cands.length * ROW_H)}px" onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
          <div style="height:{cands.length * ROW_H}px; position:relative">
            {#each visible as r, i (r.track_id)}
              <div class="row" style="top:{(first + i) * ROW_H}px; height:{ROW_H}px" title={r.path}>
                <span class="name">{r.artist ? r.artist + " – " : ""}{r.title}</span>
                <span class="src">{fmt(r.source_format)} {bitrate(r.source_bitrate_kbps)}</span>
                <span class="arrow">→</span>
                <span class="dst">{format.toUpperCase()} {bitrate(r.target_bitrate_kbps)}</span>
              </div>
            {/each}
          </div>
        </div>
        <label class="switch">
          <input type="checkbox" bind:checked={switchOn} disabled={busy} />
          Switch these tracks to the new files in {libList}
        </label>
        <p class="note small">
          Cues, loops, grids, ratings and playlists are kept. The original files stay on disk. A backup is made first and
          the switch can be undone here. {#if rekordboxFound || engineFound}{[rekordboxFound ? "Rekordbox" : "", engineFound ? "Engine DJ" : ""].filter(Boolean).join(" and ")} must be closed.{/if}
        </p>
        <div class="actions">
          <button class="apply" disabled={busy} onclick={run}>{running ? "Converting…" : `Convert ${cands.length} file${cands.length === 1 ? "" : "s"}`}</button>
          {#if running}
            <button onclick={() => void convertCancel()}>Cancel</button>
            {#if progress}
              <progress value={progress.done} max={Math.max(1, progress.total)}></progress>
              <span class="muted">{progress.done} of {progress.total}{progress.current ? `: ${progress.current}` : ""}</span>
            {/if}
          {/if}
        </div>
      {/if}
    {/if}

    {#if results.length}
      <h3>Result: {okCount} converted{#if okCount < results.length}, {results.length - okCount} failed{/if}{#if wasCancelled} (cancelled){/if}</h3>
      <ul class="results">
        {#each results as r (r.track_id)}
          <li class:bad={!r.ok}>
            <span class="status">{r.ok ? "Done" : "Failed"}</span>
            <span class="name">{label(r.track_id)}</span>
            <span class="muted path">{r.ok ? r.new_path : r.error}</span>
            {#if r.switch_error}<span class="err path">{r.switch_error}</span>{/if}
          </li>
        {/each}
      </ul>
    {/if}

    {#if lastSwitch}
      <h3>Switch{lastSwitch.undone ? " (undone)" : ""}</h3>
      {@render outcome(lastSwitch)}
      {#if !lastSwitch.undone}
        <button class="apply" disabled={undoing !== null} onclick={() => lastSwitch && undo(lastSwitch.id)}>
          {undoing === lastSwitch.id ? "Undoing…" : "Undo switch"}
        </button>
      {/if}
    {/if}

    {#if history.length}
      <h3>Earlier switches</h3>
      <ul class="results">
        {#each history as h (h.id)}
          <li>
            <span class="muted when">{when(h.created_at)}</span>
            <span class="name">{h.label}</span>
            <span class="muted">{h.count} track{h.count === 1 ? "" : "s"}</span>
            {#if h.undone}
              <span class="muted undone">Undone</span>
            {:else}
              <button class="link" disabled={undoing !== null} onclick={() => undo(h.id)}>{undoing === h.id ? "Undoing…" : "Undo"}</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
  {#if error}<p class="err big">{error}</p>{/if}
</div>

{#snippet outcome(s: SwitchSummary)}
  <ul class="results">
    {#each outcomes(s) as [name, l] (name)}
      <li class:bad={!!l.error} style="flex-direction:column; gap:2px">
        <div style="display:flex; gap:10px">
          <strong style="width:90px">{name}</strong>
          <span>{l.switched} switched{#if l.skipped.length}, {l.skipped.length} skipped{/if}</span>
        </div>
        {#if l.error}<span class="err">{l.error}</span>{/if}
        {#if l.skipped.length}
          <details>
            <summary class="muted">Skipped tracks</summary>
            <ul class="skips">
              {#each l.skipped as k (k.path)}<li><span class="path-full">{k.path}</span>: {k.reason}</li>{/each}
            </ul>
          </details>
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#snippet node(p: PlaylistRow, depth: number)}
  <div class="node" style:padding-left="{depth * 16}px">
    {#if p.is_folder}
      <button class="fold" disabled={busy} onclick={() => toggleFold(p.id)} aria-label={collapsed.has(p.id) ? "Expand" : "Collapse"}>{collapsed.has(p.id) ? "▸" : "▾"}</button>
    {:else}
      <span class="fold"></span>
    {/if}
    <label>
      <input type="checkbox" checked={checkState(p) === "all"} use:indeterminate={checkState(p) === "some"} disabled={busy} onchange={() => toggleNode(p)} />
      {#if p.is_folder}<b>{p.name}</b>{:else}{p.name}{/if}
      <span class="muted">({p.is_folder ? `${leaves(p).filter((i) => chosen.has(i)).length}/${leaves(p).length}` : p.track_count})</span>
    </label>
  </div>
  {#if p.is_folder && !collapsed.has(p.id)}
    {#each children.get(p.id) ?? [] as c (c.id)}{@render node(c, depth + 1)}{/each}
  {/if}
{/snippet}

<style>
  .convert { padding: 16px; height: 100%; overflow: auto; font-size: 13px; }
  .bar { display: flex; gap: 16px; align-items: center; margin-bottom: 8px; }
  .muted { color: var(--muted); }
  .note { color: var(--muted); max-width: 70ch; margin: 0 0 12px; }
  .err { color: var(--danger); }
  .err.big { font-weight: 600; padding: 8px 10px; border: 1px solid var(--danger); border-radius: 4px; }
  .note.small { font-size: 12px; margin: 4px 0 0; }
  .switch { display: flex; gap: 8px; align-items: center; margin-top: 12px; }
  .when { width: 160px; }
  .undone { width: 50px; }
  .skips { margin: 4px 0 0; padding-left: 16px; font-size: 12px; }
  .scope { display: flex; flex-wrap: wrap; gap: 12px; margin-bottom: 8px; }
  /* Playlists fill the width in columns and use most of the tab's height. */
  .pls { width: 100%; max-height: max(260px, calc(100vh - 400px)); overflow: auto; display: grid; grid-template-columns: repeat(auto-fill, minmax(240px, 1fr)); gap: 2px 16px; align-content: start; border: 1px solid var(--border); border-radius: 4px; padding: 8px; }
  .pls label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .top { break-inside: avoid; }
  .node { display: flex; align-items: center; gap: 2px; min-width: 0; }
  .fold { width: 18px; flex: none; background: none; border: none; color: var(--muted); cursor: pointer; padding: 0; }
  .link { background: none; border: none; color: var(--accent); cursor: pointer; padding: 0; }
  .table { overflow-y: auto; border: 1px solid var(--border); border-radius: 4px; }
  .row { position: absolute; left: 0; right: 0; display: flex; align-items: center; gap: 10px; padding: 0 10px; box-sizing: border-box; border-bottom: 1px solid var(--border); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .src { width: 120px; color: var(--muted); }
  .dst { width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .actions { display: flex; align-items: center; gap: 12px; margin-top: 12px; }
  .apply { background: var(--accent); color: #fff; border: none; border-radius: 4px; padding: 6px 16px; min-width: 150px; cursor: pointer; }
  .apply:disabled { opacity: 0.5; cursor: default; }
  progress { width: 220px; }
  .results { list-style: none; padding: 0; margin: 0; }
  .results li { display: flex; gap: 10px; padding: 3px 0; border-bottom: 1px solid var(--border); }
  .results .status { width: 50px; }
  .results li.bad .status { color: var(--danger); }
  .path { flex: 2; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
