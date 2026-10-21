<script lang="ts">
  // Sync → USB stick: export playlists from Rekordbox's library on this
  // computer to a stick, in both Rekordbox formats (older and newer
  // players), with the audio. Only ever by hand; the stick is a target.
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { djApps, type SourceSpec } from "$lib/api";
  import { flash, track } from "$lib/status.svelte";
  import PlaylistPicker from "./PlaylistPicker.svelte";
  import {
    stickDrives,
    stickEject,
    stickExportApply,
    stickExportPreview,
    syncSourcePlaylists,
    type Drive,
    type PlaylistOutline,
    type StickOutcome,
    type StickPreview,
  } from "./api";

  let source: SourceSpec | null = $state(null);
  let drives: Drive[] = $state([]);
  let stick = $state("");
  let outline: PlaylistOutline[] = $state([]);
  let selected: string[][] = $state([]);
  let preview: StickPreview | null = $state(null);
  let result: StickOutcome | null = $state(null);
  let toRekordbox = $state(true);
  let toEngine = $state(false);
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
    void [stick, chosen, toRekordbox, toEngine];
    preview = null;
  });
  const drive = $derived(drives.find((d) => d.root === stick));
  // Engine DJ needs a library on the stick already.
  $effect(() => {
    if (drive && !drive.engine) toEngine = false;
  });

  async function runPreview() {
    if (!source || !stick || !chosen.length) return;
    busy = "Checking the stick…";
    error = "";
    result = null;
    try {
      preview = await track(
        "Preparing the stick export…",
        stickExportPreview(source, stick, chosen, toRekordbox, toEngine),
      );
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

  async function eject() {
    const name = stickName;
    busy = "Ejecting…";
    error = "";
    try {
      await track(`Ejecting ${name}…`, stickEject(stick));
      flash(`${name} was ejected: you can unplug it now.`, 8000);
      result = null;
      preview = null;
      await loadDrives();
    } catch (e) {
      error = `Couldn't eject ${name}: ${e}`;
    } finally {
      busy = "";
    }
  }

  const stickName = $derived(drives.find((d) => d.root === stick)?.name ?? "the stick");
</script>

<div class="stick">
  <form class="options" onsubmit={(e) => (e.preventDefault(), runPreview())}>
    <h2>Export to a USB stick</h2>
    <p class="hint">
      Copies playlists from Rekordbox's library on this computer to a stick, with the music, cues, loops and grids:
      for Pioneer players (both Rekordbox formats, older and newer players) and/or Denon players (Engine DJ).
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
      <button type="button" class="secondary" onclick={eject} disabled={!stick || busy !== ""} title="Eject the stick so it can be unplugged safely">Eject</button>
    </label>
    <h3>Write for</h3>
    <label class="check">
      <input type="checkbox" bind:checked={toRekordbox} />
      Rekordbox (Pioneer players)
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={toEngine} disabled={!drive?.engine} />
      Engine DJ (Denon players)
    </label>
    {#if drive && !drive.engine}
      <p class="hint">
        This stick has no Engine DJ library yet. Plug it in with Engine DJ open once, so Engine DJ sets one up, then
        refresh.
      </p>
    {/if}
    <h3>Playlists</h3>
    <div class="picker">
      {#if outline.length}
        <PlaylistPicker nodes={outline} bind:selected />
      {:else}
        <p class="muted">Loading playlists…</p>
      {/if}
    </div>
    <button class="primary" type="submit" disabled={!stick || !chosen.length || (!toRekordbox && !toEngine) || busy !== ""}>
      {busy || `Preview export (${chosen.length})`}
    </button>
  </form>

  <section class="result">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if result}
      <h2>Exported to {stickName}</h2>
      {#if result.rekordbox}
        {@const r = result.rekordbox}
        <h3>Rekordbox</h3>
        <ul class="stats">
          <li><b>{r.summary.playlists.length}</b> playlists</li>
          <li><b>{r.summary.tracks}</b> tracks ({r.copied} copied, {r.kept} already there)</li>
        </ul>
        {#if !r.onelibrary}
          <p class="banner warn">
            The database for newer players couldn't be written{r.onelibrary_error ? `: ${r.onelibrary_error}` : ""}. Older
            players can use the stick.
          </p>
        {/if}
        {#if r.backup_dir}<p class="hint">The stick's previous Rekordbox database was backed up: <code>{r.backup_dir}</code></p>{/if}
      {/if}
      {#if result.engine}
        {@const e = result.engine}
        <h3>Engine DJ</h3>
        <ul class="stats">
          <li><b>{e.tracks_added.length}</b> tracks added</li>
          <li><b>{e.tracks_updated.length}</b> updated</li>
          <li><b>{e.playlists_created.length}</b> playlists created</li>
          <li><b>{e.playlists_changed.length}</b> changed</li>
        </ul>
        {#if e.skipped.length}<p class="hint">{e.skipped.length} tracks left out.</p>{/if}
      {/if}
      <div class="actions">
        <button class="primary" onclick={eject} disabled={busy !== ""}>{busy || `Eject ${stickName}`}</button>
      </div>
    {:else if preview}
      <h2>Preview</h2>
      {#if preview.rekordbox}
        {@const r = preview.rekordbox}
        <h3>Rekordbox</h3>
        <ul class="stats">
          <li><b>{r.playlists.length}</b> playlists</li>
          <li><b>{r.tracks}</b> tracks</li>
          {#if r.skipped.length}<li><b>{r.skipped.length}</b> left out</li>{/if}
        </ul>
        {#if r.kept_from_stick.length}
          <p class="hint">Already on the stick and exported again from your library: {r.kept_from_stick.join(", ")}.</p>
        {/if}
        {#if r.dropped_from_stick.length}
          <p class="banner warn">
            These playlists on the stick aren't in your library, so they'll leave the stick's Rekordbox list (their music
            stays on the stick): {r.dropped_from_stick.join(", ")}.
          </p>
        {/if}
        {#if r.skipped.length}
          <details>
            <summary>Left out ({r.skipped.length})</summary>
            <ul>{#each r.skipped as [name, why]}<li>{name} <span class="muted">— {why}</span></li>{/each}</ul>
          </details>
        {/if}
      {/if}
      {#if preview.engine}
        <h3>Engine DJ</h3>
        <ul class="stats">
          <li><b>{preview.engine.playlists.length}</b> playlists</li>
          <li><b>{preview.engine.tracks}</b> tracks</li>
        </ul>
        <p class="hint">
          Added to the stick's Engine DJ library (nothing on it is removed), using the same music files on the stick.
          Engine DJ must be closed.
        </p>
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
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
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
