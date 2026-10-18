<script lang="ts">
  // Sync one DJ library into another: choose source, target and options,
  // preview exactly what will change, then sync. A verified backup of the
  // target is always taken first.
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import {
    engineRunning,
    syncApply,
    syncPreview,
    syncSourcePlaylists,
    type CueSelection,
    type DetectedLibraries,
    type PlaylistOutline,
    type SourceSpec,
    type SyncMode,
    type SyncOptions,
    type SyncResult,
    type SyncSummary,
  } from "$lib/api";
  import PlaylistPicker from "$lib/PlaylistPicker.svelte";

  interface Props {
    detected: DetectedLibraries;
    onshowbackups: () => void;
  }
  let { detected, onshowbackups }: Props = $props();

  // ---- Choices ----
  let sourceKind: "rekordbox_db" | "rekordbox_xml" = $state("rekordbox_db");
  let xmlPath: string | null = $state(null);
  let targetPath: string | null = $state(null); // null = detected Engine library
  let scope: "full" | "playlists" = $state("full");
  let selected: string[][] = $state([]);
  let mode: SyncMode = $state("merge");
  let cues: CueSelection = $state("hot_only");
  let keepDuplicates = $state(false);
  let overwrite = $state(false);
  let lockGrids = $state(true);

  // ---- State ----
  let outline: PlaylistOutline[] = $state([]);
  let outlineError = $state("");
  let preview: SyncSummary | null = $state(null);
  let result: SyncResult | null = $state(null);
  let busy = $state("");
  let error = $state("");
  let running = $state(false);

  const source: SourceSpec | null = $derived(
    sourceKind === "rekordbox_db"
      ? { kind: "rekordbox_db", path: null }
      : xmlPath
        ? { kind: "rekordbox_xml", path: xmlPath }
        : null,
  );
  const options: SyncOptions = $derived({
    mode,
    cues,
    keep_duplicate_cues: keepDuplicates,
    overwrite_performance: overwrite,
    lock_beatgrids: lockGrids,
    playlists: scope === "full" ? [] : selected,
  });
  const targetLabel = $derived(targetPath ?? detected.engine_dj ?? "");
  const canPreview = $derived(
    source !== null && targetLabel !== "" && (scope === "full" || selected.length > 0) && busy === "",
  );

  // Any change to the choices invalidates the preview.
  $effect(() => {
    void [source, targetPath, options];
    preview = null;
    error = "";
  });

  // Load the source's playlists when choosing playlists to sync.
  $effect(() => {
    const s = source;
    if (scope !== "playlists" || !s) return;
    outline = [];
    outlineError = "";
    syncSourcePlaylists(s)
      .then((o) => (outline = o))
      .catch((e) => (outlineError = String(e)));
  });

  async function chooseXml() {
    const path = await open({ title: "Choose a Rekordbox XML export", filters: [{ name: "Rekordbox XML", extensions: ["xml"] }] });
    if (typeof path === "string") xmlPath = path;
  }

  async function chooseTarget() {
    const path = await open({ title: "Choose an Engine Library folder", directory: true });
    if (typeof path === "string") targetPath = path;
  }

  async function runPreview() {
    if (!source) return;
    busy = "Comparing libraries…";
    error = "";
    result = null;
    try {
      preview = await syncPreview(source, targetPath, options);
      running = await engineRunning();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  async function runSync() {
    if (!source || !preview) return;
    running = await engineRunning();
    if (running) {
      error = "Engine DJ is open. Close it, then sync again.";
      return;
    }
    if (mode === "rewrite" && (preview.playlists_removed.length > 0 || preview.playlists_changed.some((p) => p.removed > 0))) {
      const ok = await ask(
        "Rewrite will remove playlists and playlist entries from Engine DJ that aren't in the source. A backup is taken first and can be restored.",
        { title: "Remove items from Engine DJ?", kind: "warning", okLabel: "Sync and remove" },
      );
      if (!ok) return;
    }
    busy = "Backing up and syncing…";
    error = "";
    try {
      result = await syncApply(source, targetPath, options, preview);
      preview = null;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  function count(n: number, word: string) {
    return `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
  }
</script>

<div class="sync">
  <form class="options" onsubmit={(e) => (e.preventDefault(), runPreview())}>
    <h2>Sync</h2>

    <label class="row">
      <span>From</span>
      <select bind:value={sourceKind}>
        <option value="rekordbox_db" disabled={!detected.rekordbox_db}>
          Rekordbox{detected.rekordbox_db ? "" : " (not found)"}
        </option>
        <option value="rekordbox_xml">Rekordbox XML file</option>
      </select>
    </label>
    {#if sourceKind === "rekordbox_xml"}
      <div class="row sub">
        <span></span>
        <button type="button" class="link" onclick={chooseXml}>{xmlPath ?? "Choose file…"}</button>
      </div>
    {/if}

    <div class="row">
      <span>To</span>
      <div class="target">
        <div class="path" title={targetLabel}>Engine DJ · {targetLabel || "not found"}</div>
        <button type="button" class="link" onclick={chooseTarget}>Other folder…</button>
        {#if targetPath}
          <button type="button" class="link" onclick={() => (targetPath = null)}>Use this Mac's library</button>
        {/if}
      </div>
    </div>

    <div class="row">
      <span>What</span>
      <div class="segmented">
        <button type="button" class:on={scope === "full"} onclick={() => (scope = "full")}>Full library</button>
        <button type="button" class:on={scope === "playlists"} onclick={() => (scope = "playlists")}>Playlists</button>
      </div>
    </div>
    {#if scope === "playlists"}
      <div class="picker">
        {#if outlineError}
          <p class="error">{outlineError}</p>
        {:else if outline.length === 0}
          <p class="muted">Loading playlists…</p>
        {:else}
          <PlaylistPicker nodes={outline} bind:selected />
        {/if}
      </div>
    {/if}

    <div class="row">
      <span>Mode</span>
      <div class="segmented">
        <button type="button" class:on={mode === "merge"} onclick={() => (mode = "merge")}>Merge</button>
        <button type="button" class:on={mode === "rewrite"} onclick={() => (mode = "rewrite")}>Rewrite</button>
      </div>
    </div>
    <p class="hint">
      {#if mode === "merge"}
        Adds what's missing. Never removes anything from Engine DJ.
      {:else}
        <strong class="warn">Makes Engine's playlists match the source:</strong> playlists and entries not in the
        source are removed.
      {/if}
    </p>

    <h3>Cues & beatgrids</h3>
    <label class="row">
      <span>Cues</span>
      <select bind:value={cues}>
        <option value="hot_only">Hot cues only</option>
        <option value="memory_only">Memory cues only</option>
        <option value="both">Hot and memory cues</option>
      </select>
    </label>
    <p class="hint">Engine DJ has no memory cues; they're placed in free hot cue slots.</p>
    <label class="check">
      <input type="checkbox" bind:checked={overwrite} />
      Overwrite cues & beatgrids on tracks Engine already has
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={keepDuplicates} />
      Keep duplicate cues (same position as an existing cue)
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={lockGrids} />
      Lock beatgrids so Engine doesn't re-analyse them
    </label>

    <div class="actions">
      <button type="submit" class="primary" disabled={!canPreview}>{busy && !preview ? busy : "Preview changes"}</button>
    </div>
    <p class="hint">A verified backup of the Engine library is always made before syncing.</p>
  </form>

  <section class="results">
    {#if error}
      <p class="banner error">{error}</p>
    {/if}

    {#if result}
      <div class="done">
        <h2>Sync complete</h2>
        {@render summaryView(result.summary)}
        <p class="hint">
          Backup saved before syncing: <code>{result.backup_dir}</code>
          <button class="link" onclick={onshowbackups}>View backups</button>
        </p>
      </div>
    {:else if preview}
      <h2>Preview</h2>
      {#if running}
        <p class="banner error">Engine DJ is open. Close it before syncing.</p>
      {/if}
      {#if preview.tracks_added.length + preview.tracks_updated.length + preview.playlists_created.length + preview.playlists_changed.length + preview.playlists_removed.length === 0}
        <p class="muted">Everything is already in sync. Nothing to do.</p>
      {:else}
        {@render summaryView(preview)}
        <div class="actions">
          <button class="primary" onclick={runSync} disabled={busy !== ""}>{busy || "Sync now"}</button>
        </div>
      {/if}
    {:else}
      <div class="empty">
        <p>Choose what to sync, then preview the changes.</p>
        <p class="muted">Nothing is written until you press “Sync now”.</p>
      </div>
    {/if}
  </section>
</div>

{#snippet summaryView(s: SyncSummary)}
  <ul class="stats">
    <li><b>{s.tracks_added.length}</b> tracks added</li>
    <li><b>{s.tracks_updated.length}</b> tracks get cues / grids</li>
    <li><b>{s.playlists_created.length}</b> playlists created</li>
    <li><b>{s.playlists_changed.length}</b> playlists changed</li>
    {#if s.playlists_removed.length}<li class="warn"><b>{s.playlists_removed.length}</b> playlists removed</li>{/if}
    {#if s.skipped.length}<li><b>{s.skipped.length}</b> tracks skipped</li>{/if}
  </ul>
  {#if s.mp3_offsets_estimated}
    <p class="hint">
      {count(s.mp3_offsets_estimated, "MP3")}: cue and grid timing converted with Krate's MP3 offset rule (matches Engine for
      ~98% of files).
    </p>
  {/if}
  {#if s.playlists_removed.length}
    <details open>
      <summary class="warn">Playlists removed ({s.playlists_removed.length})</summary>
      <ul>{#each s.playlists_removed as p}<li>{p}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.playlists_created.length}
    <details>
      <summary>Playlists created ({s.playlists_created.length})</summary>
      <ul>{#each s.playlists_created as p}<li>{p}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.playlists_changed.length}
    <details>
      <summary>Playlists changed ({s.playlists_changed.length})</summary>
      <ul>
        {#each s.playlists_changed as p}
          <li>{p.path} <span class="muted">+{p.added}{p.removed ? ` −${p.removed}` : ""}</span></li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if s.tracks_added.length}
    <details>
      <summary>Tracks added ({s.tracks_added.length})</summary>
      <ul>{#each s.tracks_added as t}<li>{t}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.tracks_updated.length}
    <details>
      <summary>Tracks updated ({s.tracks_updated.length})</summary>
      <ul>
        {#each s.tracks_updated as t}
          <li>
            {t.title}
            <span class="muted">
              {t.cues_added ? `+${t.cues_added} cues ` : ""}{t.loops_added ? `+${t.loops_added} loops ` : ""}{t.beatgrid !== "unchanged" ? `grid ${t.beatgrid}` : ""}
            </span>
          </li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if s.skipped.length}
    <details>
      <summary>Skipped ({s.skipped.length})</summary>
      <ul>{#each s.skipped as t}<li>{t.title} <span class="muted">— {t.reason}</span></li>{/each}</ul>
    </details>
  {/if}
{/snippet}

<style>
  .sync {
    display: grid;
    grid-template-columns: minmax(340px, 420px) 1fr;
    height: 100%;
    min-height: 0;
  }
  .options {
    border-right: 1px solid var(--border);
    background: var(--panel);
    padding: 16px 20px;
    overflow-y: auto;
    font-size: 13px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 14px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 20px 0 10px;
  }
  .row {
    display: grid;
    grid-template-columns: 56px 1fr;
    align-items: center;
    gap: 10px;
    margin-bottom: 10px;
  }
  .row > span:first-child {
    color: var(--muted);
  }
  .row.sub {
    margin-top: -4px;
  }
  select {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 8px;
    font: inherit;
  }
  .target {
    min-width: 0;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    margin-right: 10px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: left;
  }
  .segmented {
    display: inline-flex;
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow: hidden;
    width: fit-content;
  }
  .segmented button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    padding: 6px 14px;
    cursor: pointer;
  }
  .segmented button.on {
    background: var(--accent-bg);
    color: var(--text);
  }
  .picker {
    margin: 0 0 12px 66px;
    max-height: 260px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px;
    background: var(--bg);
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin-bottom: 8px;
    cursor: pointer;
  }
  .hint {
    color: var(--muted);
    font-size: 12px;
    margin: 0 0 10px;
  }
  .warn {
    color: #ffb454;
  }
  .actions {
    margin: 18px 0 10px;
  }
  .primary {
    background: var(--accent);
    color: white;
    border: none;
    border-radius: 6px;
    padding: 8px 16px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .results {
    padding: 16px 24px;
    overflow-y: auto;
    font-size: 13px;
  }
  .empty {
    margin-top: 80px;
    text-align: center;
  }
  .muted {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
    background: #3a1d1d;
  }
  .stats {
    list-style: none;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    margin: 0 0 14px;
  }
  .stats b {
    font-size: 18px;
    margin-right: 4px;
  }
  details {
    margin-bottom: 8px;
  }
  summary {
    cursor: pointer;
    padding: 4px 0;
  }
  details ul {
    margin: 4px 0 8px;
    padding-left: 22px;
    max-height: 240px;
    overflow-y: auto;
  }
  code {
    font-size: 11px;
  }
</style>
