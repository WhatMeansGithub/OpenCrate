<script lang="ts">
  // Convert: turn the selected tracks into another audio format with FFmpeg.
  // Originals are never touched; the new file is added next to each one.
  import { onDestroy, onMount } from "svelte";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import type { TabProps } from "$lib/features/types";
  import {
    convertPreview, convertRun, convertStatus, FORMATS, onConvertProgress, switchHistory, switchUndo,
    type ConvertProgress, type Format, type LibSummary, type PreviewRow, type ResultRow, type SwitchSummary,
  } from "./api";
  import { convertSelection } from "./selection.svelte";

  let { ctx }: TabProps = $props();

  const ROW_H = 30;
  const VIEW_H = 380;

  let installed = $state<boolean | null>(null);
  let moduleId = $state("ffmpeg");
  let format = $state<Format>("flac");
  let rows = $state<PreviewRow[]>([]);
  let ticked = $state(new Set<number>());
  let loading = $state(false);
  let running = $state(false);
  let progress = $state<ConvertProgress | null>(null);
  let results = $state<ResultRow[]>([]);
  let error = $state("");
  let rekordboxFound = $state(false);
  let engineFound = $state(false);
  let switchOn = $state(true);
  let lastSwitch = $state<SwitchSummary | null>(null);
  let history = $state<SwitchSummary[]>([]);
  let undoing = $state<string | null>(null);
  let scrollTop = $state(0);
  let unlisten: UnlistenFn | undefined;

  const ids = $derived(convertSelection.ids);
  const allowedCount = $derived(rows.filter((r) => r.allowed).length);
  const refused = $derived(rows.filter((r) => !r.allowed));
  const toConvert = $derived(rows.filter((r) => r.allowed && ticked.has(r.track_id)));
  const byId = $derived(new Map(rows.map((r) => [r.track_id, r])));
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - 5));
  const visible = $derived(rows.slice(first, first + Math.ceil(VIEW_H / ROW_H) + 10));

  onMount(async () => {
    try {
      const s = await convertStatus();
      installed = s.installed;
      moduleId = s.module_id;
      rekordboxFound = s.rekordbox_found;
      engineFound = s.engine_found;
    } catch (e) {
      error = String(e);
    }
    void loadHistory();
    unlisten = await onConvertProgress((p) => (progress = p));
  });
  onDestroy(() => unlisten?.());

  // Re-preview when the tracks or the format change.
  $effect(() => {
    const f = format;
    const list = ids;
    if (installed) void loadPreview(list, f);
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

  async function loadPreview(list: number[], f: Format) {
    results = [];
    lastSwitch = null;
    error = "";
    if (!list.length) {
      rows = [];
      ticked = new Set();
      return;
    }
    loading = true;
    try {
      const r = await convertPreview(list, f);
      // Ignore an answer for a choice the user has already changed.
      if (list !== convertSelection.ids || f !== format) return;
      rows = r;
      ticked = new Set(r.filter((x) => x.allowed).map((x) => x.track_id));
      scrollTop = 0;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  function toggle(id: number) {
    const next = new Set(ticked);
    if (!next.delete(id)) next.add(id);
    ticked = next;
  }
  const setAll = (on: boolean) => (ticked = on ? new Set(rows.filter((r) => r.allowed).map((r) => r.track_id)) : new Set());

  async function run() {
    const list = toConvert.map((r) => r.track_id);
    if (!list.length || running) return;
    running = true;
    error = "";
    results = [];
    lastSwitch = null;
    progress = { done: 0, total: list.length, current: "" };
    try {
      const r = await convertRun(list, format, switchOn);
      results = r.rows;
      lastSwitch = r.switch;
      await refreshAll();
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
      progress = null;
      void loadHistory();
    }
  }

  const bitrate = (k: number | null) => (k ? `${k} kbps` : "");
  const fmt = (f: Format | null) => (f ? f.toUpperCase() : "?");
  const label = (id: number) => {
    const r = byId.get(id);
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
    <div class="bar">
      <label>
        Convert to
        <select bind:value={format} disabled={running}>
          {#each FORMATS as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
        </select>
      </label>
      <span class="muted">{ids.length} track{ids.length === 1 ? "" : "s"} selected</span>
    </div>
    <p class="note">
      Originals are kept. Each new file is added next to its original, and OpenCrate does not delete anything.
      Converting never upconverts: a lossy track (MP3, AAC) can't become lossless or a higher bitrate, because that
      only makes bigger files with no extra quality.
    </p>

    {#if !ids.length}
      <p class="muted">Select tracks in the Library, right-click and choose "Convert…".</p>
    {:else if loading}
      <p class="muted">Checking tracks…</p>
    {:else if rows.length}
      <div class="toolbar">
        <span>{allowedCount} can be converted{#if refused.length}, {refused.length} refused{/if}</span>
        <span class="spacer"></span>
        <button class="link" onclick={() => setAll(true)} disabled={running}>Select all</button>
        <button class="link" onclick={() => setAll(false)} disabled={running}>Select none</button>
      </div>
      <div class="table" style="height:{Math.min(VIEW_H, rows.length * ROW_H)}px" onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
        <div style="height:{rows.length * ROW_H}px; position:relative">
          {#each visible as r, i (r.track_id)}
            <div class="row" class:refused={!r.allowed} style="top:{(first + i) * ROW_H}px; height:{ROW_H}px" title={r.reason ?? r.path}>
              <input type="checkbox" disabled={!r.allowed || running} checked={r.allowed && ticked.has(r.track_id)} onchange={() => toggle(r.track_id)} />
              <span class="name">{r.artist ? r.artist + " – " : ""}{r.title}</span>
              <span class="src">{fmt(r.source_format)} {bitrate(r.source_bitrate_kbps)}</span>
              <span class="arrow">→</span>
              <span class="dst">{#if r.allowed}{format.toUpperCase()} {bitrate(r.target_bitrate_kbps)}{:else}<em>{r.reason ?? "Not allowed"}</em>{/if}</span>
            </div>
          {/each}
        </div>
      </div>

      <label class="switch">
        <input type="checkbox" bind:checked={switchOn} disabled={running} />
        Switch these tracks to the new files in {libList}
      </label>
      <p class="note small">
        Cues, loops, grids, ratings and playlists are kept. The original files stay on disk. A backup is made first and
        the switch can be undone here. {#if rekordboxFound || engineFound}{[rekordboxFound ? "Rekordbox" : "", engineFound ? "Engine DJ" : ""].filter(Boolean).join(" and ")} must be closed.{/if}
      </p>

      <div class="actions">
        <button class="apply" disabled={running || !toConvert.length} onclick={run}>
          {running ? "Converting…" : `Convert ${toConvert.length} track${toConvert.length === 1 ? "" : "s"}`}
        </button>
        {#if progress}
          <progress value={progress.done} max={Math.max(1, progress.total)}></progress>
          <span class="muted">{progress.done} of {progress.total}{progress.current ? `: ${progress.current}` : ""}</span>
        {/if}
      </div>
    {/if}

    {#if results.length}
      <h3>Result: {okCount} converted{#if okCount < results.length}, {results.length - okCount} failed{/if}</h3>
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
  .toolbar { display: flex; gap: 8px; align-items: center; margin-bottom: 6px; }
  .spacer { flex: 1; }
  .link { background: none; border: none; color: var(--accent); cursor: pointer; padding: 0; }
  .table { overflow-y: auto; border: 1px solid var(--border); border-radius: 4px; }
  .row { position: absolute; left: 0; right: 0; display: flex; align-items: center; gap: 10px; padding: 0 10px; box-sizing: border-box; border-bottom: 1px solid var(--border); }
  .row.refused { opacity: 0.55; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .src { width: 120px; color: var(--muted); }
  .dst { width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .actions { display: flex; align-items: center; gap: 12px; margin-top: 12px; }
  .apply { background: var(--accent); color: #fff; border: none; border-radius: 4px; padding: 6px 16px; cursor: pointer; }
  .apply:disabled { opacity: 0.5; cursor: default; }
  progress { width: 220px; }
  .results { list-style: none; padding: 0; margin: 0; }
  .results li { display: flex; gap: 10px; padding: 3px 0; border-bottom: 1px solid var(--border); }
  .results .status { width: 50px; }
  .results li.bad .status { color: var(--danger); }
  .path { flex: 2; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
