<script lang="ts">
  // Backup manager: every backup OpenCrate made, what the sync after it did, and
  // exactly what restoring it would revert - then restore.
  import { track } from "$lib/status.svelte";
  import { onMount } from "svelte";
  import { ask } from "$lib/dialog.svelte";
  import {
    backupBytes,
    backupChanges,
    deleteBackups,
    formatBytes,
    listBackups,
    restoreBackup,
    type BackupInfo,
    type LibraryDiff,
  } from "$lib/features/backups/api";

  interface Props {
    /** Called after a restore, so imported libraries can refresh. */
    onrestored: () => void;
    /** Called after backups were deleted or listed (disk summary). */
    onsized?: (bytes: number) => void;
  }
  let { onrestored, onsized }: Props = $props();

  let backups: BackupInfo[] = $state([]);
  let loading = $state(true);
  let selectedDir: string | null = $state(null);
  let changes: LibraryDiff | null = $state(null);
  let changesError = $state("");
  let loadingChanges = $state(false);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let checked: string[] = $state([]);
  let keepN: Record<string, number> = $state({});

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
      checked = checked.filter((d) => backups.some((b) => b.dir === d));
      onsized?.(backups.reduce((n, b) => n + backupBytes(b), 0));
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

  const appName = (b: BackupInfo) => ({ engine_dj: "Engine DJ", rekordbox_db: "Rekordbox", traktor_nml: "Traktor" })[b.manifest.target.kind];
  const location = (b: BackupInfo) => {
    const t = b.manifest.target;
    return t.kind === "engine_dj" ? t.library_dir : t.kind === "traktor_nml" ? t.nml_path : t.db_path;
  };
  const when = (b: BackupInfo) => new Date(b.manifest.created_at * 1000).toLocaleString();
  const size = (b: BackupInfo) => formatBytes(backupBytes(b));

  /** Backups grouped per library, newest first. */
  const groups = $derived.by(() => {
    const map = new Map<string, BackupInfo[]>();
    for (const b of backups) map.set(location(b), [...(map.get(location(b)) ?? []), b]);
    return [...map.entries()].map(([loc, items]) => ({
      loc,
      app: appName(items[0]),
      items: items.toSorted((a, b) => b.manifest.created_at - a.manifest.created_at),
      bytes: items.reduce((n, b) => n + backupBytes(b), 0),
    }));
  });
  const totalBytes = $derived(backups.reduce((n, b) => n + backupBytes(b), 0));
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

  function toggle(dir: string) {
    checked = checked.includes(dir) ? checked.filter((d) => d !== dir) : [...checked, dir];
  }

  /** Ask, then delete these backups through the delete_backups command. */
  async function removeBackups(dirs: string[]) {
    const items = backups.filter((b) => dirs.includes(b.dir));
    if (items.length === 0) return;
    const bytes = items.reduce((n, b) => n + backupBytes(b), 0);
    const ok = await ask(
      `${plural(items.length, "backup")} will be deleted for good, freeing ${formatBytes(bytes)}. Deleted backups can't be restored and can't be brought back.${items.some((b) => b.is_current) ? "\n\nOne of them is identical to your library right now." : ""}`,
      { title: "Delete backups?", kind: "warning", okLabel: "Delete" },
    );
    if (!ok) return;
    busy = true;
    error = "";
    notice = "";
    try {
      const r = await track("Deleting backups…", deleteBackups(items.map((b) => b.dir)));
      notice = `Deleted ${plural(r.removed, "backup")}, freed ${formatBytes(r.freed_bytes)}.`;
      if (r.failed.length) error = `Couldn't delete: ${r.failed.join("; ")}`;
      checked = [];
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function keepNewest(g: { items: BackupInfo[] }) {
    const n = Math.max(0, Math.floor(keepN[g.items[0] ? location(g.items[0]) : ""] ?? 5));
    const older = g.items.slice(n).map((b) => b.dir);
    if (older.length === 0) {
      notice = `Nothing to delete: only ${plural(g.items.length, "backup")} in this library.`;
      return;
    }
    return removeBackups(older);
  }
  /** One-line summary of what the sync after this backup did. */
  /** Downloaded by a cloud restore (the others were made on this computer). */
  const fromCloud = (b: BackupInfo) => b.manifest.reason.startsWith("downloaded from the cloud");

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

{#snippet cloudIcon()}
  <span class="cloud" role="img" aria-label="From the cloud" title="Downloaded from your cloud backup">
    <svg viewBox="0 0 24 18" width="16" height="12" aria-hidden="true">
      <path d="M6.5 16a4.5 4.5 0 0 1-.6-8.96 6 6 0 0 1 11.5-1.2A5 5 0 0 1 18 16z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" />
    </svg>
  </span>
{/snippet}

<div class="manager">
  <aside>
    <h2>Backups</h2>
    <p class="hint">Made before every sync and restore - unless an identical backup already exists. The last 20 per library are kept.</p>
    {#if loading}
      <p class="muted">Loading…</p>
    {:else if backups.length === 0}
      <p class="muted">No backups yet. One is made automatically the first time you sync.</p>
    {/if}
    {#if backups.length}
      <p class="summary">{plural(backups.length, "backup")} · {formatBytes(totalBytes)}</p>
      <div class="bulk">
        <button class="small danger-text" disabled={busy || checked.length === 0} onclick={() => removeBackups(checked)}>
          Delete selected{checked.length ? ` (${checked.length})` : ""}…
        </button>
      </div>
    {/if}
    {#each groups as g (g.loc)}
      <div class="group" title={g.loc}>
        <div class="ghead">
          <strong>{g.app}</strong>
          <span class="muted">{plural(g.items.length, "backup")} · {formatBytes(g.bytes)}</span>
        </div>
        <div class="keep">
          Keep newest
          <input type="number" min="0" bind:value={keepN[g.loc]} placeholder="5" />
          <button class="small danger-text" disabled={busy} onclick={() => keepNewest({ items: g.items })}>Delete older…</button>
        </div>
      </div>
      <ul>
        {#each g.items as b (b.dir)}
          <li>
            <input type="checkbox" checked={checked.includes(b.dir)} onchange={() => toggle(b.dir)} aria-label="Select backup" />
            <button class:on={b.dir === selectedDir} onclick={() => (selectedDir = b.dir)}>
              <span class="top">
                <span class="app">{appName(b)}{#if b.is_current}<span class="badge">Current</span>{/if}{#if fromCloud(b)}{@render cloudIcon()}{/if}</span>
                <span class="date">{when(b)}</span>
              </span>
              <span class="line">{size(b)} · {syncLine(b) || b.manifest.reason}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/each}
  </aside>

  <section>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if notice}<p class="banner ok">{notice}</p>{/if}

    {#if selected}
      <header>
        <div>
          <h2>{appName(selected)} · {when(selected)}{#if fromCloud(selected)}{@render cloudIcon()}{/if}</h2>
          <dl>
            <dt>Library</dt><dd title={location(selected)}>{location(selected)}</dd>
            <dt>Reason</dt><dd>{selected.manifest.reason}</dd>
            <dt>Size</dt><dd>{size(selected)} · {selected.manifest.files.length} files, verified</dd>
            <dt>Stored in</dt><dd class="path" title={selected.dir}>{selected.dir}</dd>
          </dl>
        </div>
        <div class="actions">
          {#if !selected.is_current}
            <button class="danger" onclick={restore} disabled={busy || changes === null}>
              {busy ? "Working…" : "Restore this backup"}
            </button>
          {/if}
          <button class="plain" onclick={() => removeBackups([selected.dir])} disabled={busy}>Delete this backup…</button>
        </div>
      </header>

      {#if selected.is_current}
        <div class="banner current">
          <strong>This is your current {appName(selected)} library.</strong>
          The backup is identical to the library as it is now, so there's nothing to restore. (You can still delete it.)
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
  .cloud {
    display: inline-block;
    margin-left: 6px;
    vertical-align: -1px;
    color: var(--muted);
  }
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
    border-radius: 3px;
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
    border-radius: 3px;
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
    border-radius: 4px;
    background: var(--ok-border);
    color: var(--ok-text);
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    vertical-align: 1px;
  }
  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: stretch;
  }
  .plain {
    background: none;
    border: 1px solid var(--border);
    color: var(--danger);
    border-radius: 3px;
    padding: 6px 14px;
    font: inherit;
    cursor: pointer;
  }
  .plain:disabled {
    opacity: 0.5;
    cursor: default;
  }
  aside li {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  aside li button {
    flex: 1;
    min-width: 0;
  }
  .summary {
    font-weight: 600;
    margin: 0 0 6px;
  }
  .group {
    margin-top: 14px;
    padding: 0 4px;
  }
  .ghead {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .keep {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
    font-size: 12px;
    color: var(--muted);
  }
  .keep input {
    width: 48px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 3px;
    padding: 2px 6px;
    font: inherit;
  }
  aside button.small {
    display: inline-block;
    width: auto;
    padding: 3px 9px;
    font-size: 12px;
    border: 1px solid var(--border);
  }
  aside button.small:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .danger-text {
    color: var(--danger) !important;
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
