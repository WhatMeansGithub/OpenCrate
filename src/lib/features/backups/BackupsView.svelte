<script lang="ts">
  // Backup manager: every backup OpenCrate made, what the sync after it did, and
  // exactly what restoring it would revert - then restore.
  import { track } from "$lib/status.svelte";
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { backupChanges, listBackups, restoreBackup, type BackupInfo, type LibraryDiff } from "$lib/features/backups/api";

  interface Props {
    /** Called after a restore, so imported libraries can refresh. */
    onrestored: () => void;
  }
  let { onrestored }: Props = $props();

  let backups: BackupInfo[] = $state([]);
  let loading = $state(true);
  let selectedDir: string | null = $state(null);
  let changes: LibraryDiff | null = $state(null);
  let changesError = $state("");
  let loadingChanges = $state(false);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");

  const selected = $derived(backups.find((b) => b.dir === selectedDir) ?? null);
  /** True if no tracks or playlists differ. */
  function isEmptyDiff(d: LibraryDiff): boolean {
    return [
      d.tracks_added,
      d.tracks_removed,
      d.tracks_modified,
      d.playlists_added,
      d.playlists_removed,
      d.playlists_changed,
    ].every((list) => list.length === 0);
  }
  const noContentChanges = $derived(changes !== null && isEmptyDiff(changes));

  async function refresh() {
    try {
      backups = await listBackups();
      if (!selected) selectedDir = backups[0]?.dir ?? null;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  onMount(refresh);

  // Compare the selected backup with the current library (not needed when
  // it's byte-for-byte the current state).
  let request = 0;
  $effect(() => {
    const dir = selectedDir;
    const current = selected?.is_current ?? false;
    changes = null;
    changesError = "";
    loadingChanges = false;
    if (!dir || current) return;
    const mine = ++request;
    loadingChanges = true;
    backupChanges(dir)
      .then((d) => mine === request && (changes = d))
      .catch((e) => mine === request && (changesError = String(e)))
      .finally(() => mine === request && (loadingChanges = false));
  });

  const appName = (b: BackupInfo) => (b.manifest.target.kind === "engine_dj" ? "Engine DJ" : "Rekordbox");
  const location = (b: BackupInfo) =>
    b.manifest.target.kind === "engine_dj" ? b.manifest.target.library_dir : b.manifest.target.db_path;
  const when = (b: BackupInfo) => new Date(b.manifest.created_at * 1000).toLocaleString();
  function size(b: BackupInfo) {
    const bytes = b.manifest.files.reduce((n, f) => n + f.size, 0);
    return bytes > 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e3)} KB`;
  }
  /** One-line summary of what the sync after this backup did. */
  function syncLine(b: BackupInfo): string {
    const d = b.details;
    if (!d) {
      if (b.manifest.reason === "before restore") return "Taken before a restore";
      if (b.manifest.reason === "before saving OpenCrate edits") return "Taken before saving cue / grid edits from OpenCrate";
      return "";
    }
    const parts = [
      d.tracks_added.length && `${d.tracks_added.length} tracks added`,
      d.tracks_updated.length && `${d.tracks_updated.length} tracks updated`,
      d.playlists_created.length && `${d.playlists_created.length} playlists created`,
      d.playlists_changed.length && `${d.playlists_changed.length} changed`,
      d.playlists_removed.length && `${d.playlists_removed.length} removed`,
    ].filter(Boolean);
    return parts.length ? `Sync: ${parts.join(", ")}` : "Sync made no changes";
  }

  async function restore() {
    const b = selected;
    if (!b) return;
    const ok = await ask(
      `${appName(b)} will be put back exactly as it was on ${when(b)}. The changes listed are undone. The current state is kept in a backup first (an identical existing one is reused), so this restore can be undone too.`,
      { title: "Restore this backup?", kind: "warning", okLabel: "Restore" },
    );
    if (!ok) return;
    busy = true;
    error = "";
    notice = "";
    try {
      const { safety, safety_is_new } = await track("Restoring backup…", restoreBackup(b.dir));
      notice = safety_is_new
        ? `Restored ${appName(b)} to ${when(b)}. The previous state was saved as a new backup.`
        : `Restored ${appName(b)} to ${when(b)}. The previous state was already in a backup (${when(safety)}), so no new one was made.`;
      await refresh();
      selectedDir = safety.dir;
      onrestored();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="manager">
  <aside>
    <h2>Backups</h2>
    <p class="hint">Made before every sync and restore - unless an identical backup already exists. The last 20 per library are kept.</p>
    {#if loading}
      <p class="muted">Loading…</p>
    {:else if backups.length === 0}
      <p class="muted">No backups yet. One is made automatically the first time you sync.</p>
    {/if}
    <ul>
      {#each backups as b (b.dir)}
        <li>
          <button class:on={b.dir === selectedDir} onclick={() => (selectedDir = b.dir)}>
            <span class="top">
              <span class="app">{appName(b)}{#if b.is_current}<span class="badge">Current</span>{/if}</span>
              <span class="date">{when(b)}</span>
            </span>
            <span class="line">{syncLine(b) || b.manifest.reason}</span>
          </button>
        </li>
      {/each}
    </ul>
  </aside>

  <section>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if notice}<p class="banner ok">{notice}</p>{/if}

    {#if selected}
      <header>
        <div>
          <h2>{appName(selected)} · {when(selected)}</h2>
          <dl>
            <dt>Library</dt><dd title={location(selected)}>{location(selected)}</dd>
            <dt>Reason</dt><dd>{selected.manifest.reason}</dd>
            <dt>Size</dt><dd>{size(selected)} · {selected.manifest.files.length} files, verified</dd>
            <dt>Stored in</dt><dd class="path" title={selected.dir}>{selected.dir}</dd>
          </dl>
        </div>
        {#if !selected.is_current}
          <button class="danger" onclick={restore} disabled={busy || changes === null}>
            {busy ? "Restoring…" : "Restore this backup"}
          </button>
        {/if}
      </header>

      {#if selected.is_current}
        <div class="banner current">
          <strong>This is your current {appName(selected)} library.</strong>
          The backup is identical to the library as it is now, so there's nothing to restore.
        </div>
      {/if}

      {#if selected.details}
        {@const d = selected.details}
        <h3>What the sync after this backup did</h3>
        <p class="muted">
          {d.tracks_added.length} tracks added · {d.tracks_updated.length} tracks updated · {d.playlists_created.length} playlists
          created · {d.playlists_changed.length} changed · {d.playlists_removed.length} removed
        </p>
      {/if}

      {#if !selected.is_current}
      <h3>Restoring would undo these changes</h3>
      <p class="hint">Everything that changed in {appName(selected)} since this backup, by OpenCrate or anything else.</p>
      {/if}
      {#if selected.is_current}
        <!-- Nothing to compare. -->
      {:else if loadingChanges}
        <p class="muted">Comparing the backup with the current library…</p>
      {:else if changesError}
        <p class="banner error">{changesError}</p>
      {:else if changes}
        {#if noContentChanges}
          <div class="banner info">
            <strong>Tracks, playlists, cues and beatgrids are unchanged since this backup.</strong>
            Other data differs (for example play history or {appName(selected)}'s internal databases); restoring would
            only put that back.
          </div>
        {:else}
          <ul class="stats">
            <li><b>{changes.tracks_added.length}</b> tracks added</li>
            <li><b>{changes.tracks_removed.length}</b> tracks removed</li>
            <li><b>{changes.tracks_modified.length}</b> tracks modified</li>
            <li><b>{changes.playlists_added.length + changes.playlists_removed.length + changes.playlists_changed.length}</b> playlists changed</li>
          </ul>
          {@render list("Tracks added since (restore removes them)", changes.tracks_added)}
          {@render list("Tracks removed since (restore brings them back)", changes.tracks_removed)}
          {#if changes.tracks_modified.length}
            <details>
              <summary>Tracks modified since ({changes.tracks_modified.length})</summary>
              <ul>
                {#each changes.tracks_modified as t}
                  <li>{t.title} <span class="muted">— {t.changes.join(", ")}</span></li>
                {/each}
              </ul>
            </details>
          {/if}
          {@render list("Playlists added since", changes.playlists_added)}
          {@render list("Playlists removed since", changes.playlists_removed)}
          {#if changes.playlists_changed.length}
            <details>
              <summary>Playlists changed since ({changes.playlists_changed.length})</summary>
              {#each changes.playlists_changed as p}
                <div class="pl">
                  <div class="pl-name">{p.path}</div>
                  <ul>
                    {#each p.added as t}<li><span class="plus">+</span> {t}</li>{/each}
                    {#each p.removed as t}<li><span class="minus">−</span> {t}</li>{/each}
                  </ul>
                </div>
              {/each}
            </details>
          {/if}
        {/if}
      {/if}
    {:else if !loading && backups.length > 0}
      <p class="muted">Select a backup.</p>
    {/if}
  </section>
</div>

{#snippet list(title: string, items: string[])}
  {#if items.length}
    <details>
      <summary>{title} ({items.length})</summary>
      <ul>{#each items as t}<li>{t}</li>{/each}</ul>
    </details>
  {/if}
{/snippet}

<style>
  .manager {
    display: grid;
    grid-template-columns: 320px 1fr;
    height: 100%;
    min-height: 0;
    font-size: 13px;
  }
  aside {
    border-right: 1px solid var(--border);
    background: var(--panel);
    padding: 16px 12px;
    overflow-y: auto;
  }
  aside ul {
    list-style: none;
    padding: 0;
    margin: 8px 0 0;
  }
  aside button {
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    padding: 8px 10px;
    border-radius: 6px;
    cursor: pointer;
  }
  aside button:hover {
    background: var(--hover);
  }
  aside button.on {
    background: var(--accent-bg);
  }
  .top {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .app {
    font-weight: 600;
  }
  .date,
  .line {
    color: var(--muted);
    font-size: 12px;
  }
  .line {
    display: block;
    margin-top: 2px;
  }
  section {
    padding: 16px 24px;
    overflow-y: auto;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 6px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 22px 0 6px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }
  dl {
    display: grid;
    grid-template-columns: 80px 1fr;
    gap: 4px 12px;
    margin: 8px 0 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .path {
    font-size: 11px;
    color: var(--muted);
  }
  .hint,
  .muted {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    margin: 0 0 8px;
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
  }
  .error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .ok {
    background: var(--ok-bg);
  }
  .banner.current,
  .banner.info {
    margin: 14px 0 4px;
    line-height: 1.5;
  }
  .banner.current {
    background: var(--ok-bg);
    border: 1px solid var(--ok-border);
    color: var(--ok-text);
  }
  .banner.info {
    background: var(--warn-bg);
    border: 1px solid var(--warn-border);
    color: var(--warn-text);
  }
  .badge {
    margin-left: 8px;
    padding: 1px 7px;
    border-radius: 9px;
    background: var(--ok-border);
    color: var(--ok-text);
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    vertical-align: 1px;
  }
  .danger {
    flex: none;
    background: var(--danger-btn-bg);
    color: var(--danger-btn-text);
    border: 1px solid var(--danger-btn-border);
    border-radius: 6px;
    padding: 8px 14px;
    font: inherit;
    cursor: pointer;
  }
  .danger:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .stats {
    list-style: none;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    margin: 8px 0 12px;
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
    max-height: 260px;
    overflow-y: auto;
  }
  .pl {
    margin: 6px 0 10px 12px;
  }
  .pl-name {
    font-weight: 600;
  }
  .pl ul {
    list-style: none;
    padding-left: 8px;
  }
  .plus {
    color: var(--ok);
  }
  .minus {
    color: var(--danger);
  }
</style>
