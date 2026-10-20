<script lang="ts">
  // Sync → USB stick: export playlists from Rekordbox's library on this
  // computer to a stick, in both Rekordbox formats (older and newer
  // players), with the audio. Only ever by hand; the stick is a target.
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { djApps, type SourceSpec } from "$lib/api";
  import { track } from "$lib/status.svelte";
  import PlaylistPicker from "./PlaylistPicker.svelte";
  import {
    stickDrives,
    stickExportApply,
    stickExportPreview,
    syncSourcePlaylists,
    type Drive,
    type PlaylistOutline,
    type StickResult,
    type StickSummary,
  } from "./api";

  let source: SourceSpec | null = $state(null);
  let drives: Drive[] = $state([]);
  let stick = $state("");
  let outline: PlaylistOutline[] = $state([]);
  let selected: string[][] = $state([]);
  let preview: StickSummary | null = $state(null);
  let result: StickResult | null = $state(null);
  let busy = $state("");
  let error = $state("");
  let progress: { done: number; total: number } | null = $state(null);
  let unlisten: UnlistenFn | undefined;

  async function loadDrives() {
    drives = await stickDrives().catch(() => []);
    if (!drives.some((d) => d.root === stick)) stick = drives[0]?.root ?? "";
  }

  onMount(async () => {
    unlisten = await listen<{ done: number; total: number }>("stick-progress", (e) => (progress = e.payload));
    const rb = (await djApps().catch(() => [])).find((a) => a.id === "rekordbox_db" && a.detected);
    if (!rb) {
      error = "No Rekordbox library found on this computer.";
      return;
    }
    source = { kind: "rekordbox_db", path: rb.detected };
    outline = await syncSourcePlaylists(source).catch((e) => ((error = String(e)), []));
    await loadDrives();
  });
  onDestroy(() => unlisten?.());

  /** The playlists (paths "Folder / Name") the ticks cover. */
  const chosen = $derived.by(() => {
    const out: string[] = [];
    const walk = (nodes: PlaylistOutline[], path: string[], all: boolean) => {
      for (const n of nodes) {
        const p = [...path, n.name];
        const on = all || selected.some((s) => s.join("\u0000") === p.join("\u0000"));
        if (n.is_folder) walk(n.children, p, on);
        else if (on) out.push(p.join(" / "));
      }
    };
    walk(outline, [], false);
    return out;
  });

  // Changing what to export invalidates the preview.
  $effect(() => {
    void [stick, chosen];
    preview = null;
  });

  async function runPreview() {
    if (!source || !stick || !chosen.length) return;
    busy = "Checking the stick…";
    error = "";
    result = null;
    try {
      preview = await track("Preparing the stick export…", stickExportPreview(source, stick, chosen));
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  async function runExport() {
    if (!source || !preview) return;
    busy = "Exporting…";
    error = "";
    progress = null;
    try {
      result = await track("Exporting to the stick…", stickExportApply(source, stick, chosen, preview));
      preview = null;
      await loadDrives();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  const stickName = $derived(drives.find((d) => d.root === stick)?.name ?? "the stick");
</script>

<div class="stick">
  <form class="options" onsubmit={(e) => (e.preventDefault(), runPreview())}>
    <h2>Export to a USB stick</h2>
    <p class="hint">
      Copies playlists from Rekordbox's library on this computer to a stick, with the music, cues, loops and grids,
      in both Rekordbox formats: for older players (CDJ-2000NXS2, XDJ-XZ, CDJ-3000 before firmware 3.30) and newer
      ones (CDJ-3000X, XDJ-AZ, OPUS-QUAD).
    </p>
    <label class="row">
      <span>Stick</span>
      <select bind:value={stick}>
        {#each drives as d (d.root)}
          <option value={d.root}>{d.name}{d.rekordbox ? " · Rekordbox export" : ""}{d.engine ? " · Engine DJ" : ""}</option>
        {:else}
          <option value="">No stick connected</option>
        {/each}
      </select>
      <button type="button" class="secondary" onclick={loadDrives}>Refresh</button>
    </label>
    <h3>Playlists</h3>
    <div class="picker">
      {#if outline.length}
        <PlaylistPicker nodes={outline} bind:selected />
      {:else}
        <p class="muted">Loading playlists…</p>
      {/if}
    </div>
    <button class="primary" type="submit" disabled={!stick || !chosen.length || busy !== ""}>
      {busy || `Preview export (${chosen.length})`}
    </button>
  </form>

  <section class="result">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if result}
      <h2>Exported to {stickName}</h2>
      <ul class="stats">
        <li><b>{result.summary.playlists.length}</b> playlists</li>
        <li><b>{result.summary.tracks}</b> tracks ({result.copied} copied, {result.kept} already there)</li>
      </ul>
      {#if !result.onelibrary}
        <p class="banner warn">
          The database for newer players couldn't be written{result.onelibrary_error ? `: ${result.onelibrary_error}` : ""}.
          Older players can use the stick.
        </p>
      {/if}
      {#if result.backup_dir}<p class="hint">The stick's previous database was backed up: <code>{result.backup_dir}</code></p>{/if}
      <p class="hint">Eject the stick before unplugging it.</p>
    {:else if preview}
      <h2>Preview</h2>
      <ul class="stats">
        <li><b>{preview.playlists.length}</b> playlists</li>
        <li><b>{preview.tracks}</b> tracks</li>
        {#if preview.skipped.length}<li><b>{preview.skipped.length}</b> left out</li>{/if}
      </ul>
      {#if preview.kept_from_stick.length}
        <p class="hint">
          Already on the stick and exported again from your library: {preview.kept_from_stick.join(", ")}.
        </p>
      {/if}
      {#if preview.dropped_from_stick.length}
        <p class="banner warn">
          These playlists on the stick aren't in your library, so they'll leave the stick's list (their music stays on
          the stick): {preview.dropped_from_stick.join(", ")}.
        </p>
      {/if}
      {#if preview.skipped.length}
        <details>
          <summary>Left out ({preview.skipped.length})</summary>
          <ul>{#each preview.skipped as [name, why]}<li>{name} <span class="muted">— {why}</span></li>{/each}</ul>
        </details>
      {/if}
      {#if busy && progress}
        <progress max={progress.total} value={progress.done}></progress>
        <p class="hint">{progress.done} of {progress.total} files</p>
      {/if}
      <div class="actions">
        <button class="primary" onclick={runExport} disabled={busy !== ""}>{busy || "Export now"}</button>
      </div>
    {:else}
      <div class="empty">
        <p>Choose a stick and playlists, then preview the export.</p>
        <p class="muted">Nothing is written until you press “Export now”. The stick's current database is backed up first.</p>
      </div>
    {/if}
  </section>
</div>

<style>
  .stick {
    display: grid;
    grid-template-columns: minmax(340px, 420px) 1fr;
    height: 100%;
    min-height: 0;
  }
  .options {
    padding: 16px 20px;
    border-right: 1px solid var(--border);
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .result {
    padding: 16px 24px;
    overflow-y: auto;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .row select {
    flex: 1;
  }
  .picker {
    max-height: 340px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px;
  }
  .stats {
    display: flex;
    gap: 18px;
    list-style: none;
    padding: 0;
  }
  progress {
    width: 100%;
  }
</style>
