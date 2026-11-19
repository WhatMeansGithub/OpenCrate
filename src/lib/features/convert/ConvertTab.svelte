<script lang="ts">
  // Convert: turn the selected tracks into another audio format with FFmpeg.
  // Originals are never touched; the new file is added next to each one.
  import { onDestroy, onMount } from "svelte";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import NeedsModule from "$lib/modules/NeedsModule.svelte";
  import type { TabProps } from "$lib/features/types";
  import {
    convertPreview, convertRun, convertStatus, FORMATS, onConvertProgress,
    type ConvertProgress, type Format, type PreviewRow, type ResultRow,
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
    } catch (e) {
      error = String(e);
    }
    unlisten = await onConvertProgress((p) => (progress = p));
  });
  onDestroy(() => unlisten?.());

  // Re-preview when the tracks or the format change.
  $effect(() => {
    const f = format;
    const list = ids;
    if (installed) void loadPreview(list, f);
  });

  async function loadPreview(list: number[], f: Format) {
    results = [];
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
    progress = { done: 0, total: list.length, current: "" };
    try {
      results = await convertRun(list, format);
      window.dispatchEvent(new Event("krate:tracks-changed"));
      await ctx.refreshLibraries();
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
      progress = null;
    }
  }

  const bitrate = (k: number | null) => (k ? `${k} kbps` : "");
  const fmt = (f: Format | null) => (f ? f.toUpperCase() : "?");
  const label = (id: number) => {
    const r = byId.get(id);
    return r ? `${r.artist ? r.artist + " – " : ""}${r.title}` : `Track ${id}`;
  };
  const okCount = $derived(results.filter((r) => r.ok).length);
</script>

<div class="convert">
  {#if installed === null && !error}
    <p class="muted">Loading…</p>
  {:else if installed === false}
    <NeedsModule id={moduleId} purpose="Converting audio" onready={() => (installed = true)} />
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
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
  {#if error}<p class="err">{error}</p>{/if}
</div>

<style>
  .convert { padding: 16px; height: 100%; overflow: auto; font-size: 13px; }
  .bar { display: flex; gap: 16px; align-items: center; margin-bottom: 8px; }
  .muted { color: var(--muted); }
  .note { color: var(--muted); max-width: 70ch; margin: 0 0 12px; }
  .err { color: var(--danger); }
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
