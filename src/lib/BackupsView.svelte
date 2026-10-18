<script lang="ts">
  // Backups Krate made of DJ libraries, newest first, with restore.
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { listBackups, restoreBackup, type BackupInfo } from "$lib/api";

  let backups: BackupInfo[] = $state([]);
  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let notice = $state("");

  async function refresh() {
    try {
      backups = await listBackups();
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  onMount(refresh);

  function targetName(b: BackupInfo) {
    const t = b.manifest.target;
    return t.kind === "engine_dj" ? `Engine DJ · ${t.library_dir}` : `Rekordbox · ${t.db_path}`;
  }

  function size(b: BackupInfo) {
    const bytes = b.manifest.files.reduce((n, f) => n + f.size, 0);
    return bytes > 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e3)} KB`;
  }

  async function restore(b: BackupInfo) {
    const when = new Date(b.manifest.created_at * 1000).toLocaleString();
    const ok = await ask(
      `The library will be put back exactly as it was at ${when}. Changes made since then will be lost - but the current state is backed up first, so this can be undone.`,
      { title: "Restore this backup?", kind: "warning", okLabel: "Restore" },
    );
    if (!ok) return;
    busy = b.dir;
    error = "";
    notice = "";
    try {
      await restoreBackup(b.dir);
      notice = `Restored the backup from ${when}. The previous state was backed up first.`;
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="backups">
  <h2>Backups</h2>
  <p class="hint">
    Krate backs up a DJ library before every sync and keeps the last 20 per library. Restoring first backs up the
    current state, so a restore can be undone too.
  </p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if notice}<p class="banner ok">{notice}</p>{/if}

  {#if loading}
    <p class="muted">Loading…</p>
  {:else if backups.length === 0}
    <p class="muted">No backups yet. One is made automatically the first time you sync.</p>
  {:else}
    <table>
      <thead>
        <tr><th>When</th><th>Library</th><th>Reason</th><th>Size</th><th></th></tr>
      </thead>
      <tbody>
        {#each backups as b (b.dir)}
          <tr>
            <td>{new Date(b.manifest.created_at * 1000).toLocaleString()}</td>
            <td class="lib" title={b.dir}>{targetName(b)}</td>
            <td>{b.manifest.reason}</td>
            <td>{size(b)}</td>
            <td><button onclick={() => restore(b)} disabled={busy !== ""}>{busy === b.dir ? "Restoring…" : "Restore"}</button></td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  .backups {
    padding: 16px 24px;
    overflow-y: auto;
    height: 100%;
    box-sizing: border-box;
    font-size: 13px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 8px;
  }
  .hint,
  .muted {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    max-width: 640px;
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
  }
  .error {
    background: #3a1d1d;
    color: var(--danger);
  }
  .ok {
    background: #1d3324;
  }
  table {
    border-collapse: collapse;
    width: 100%;
    margin-top: 12px;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-weight: 600;
    border-bottom: 1px solid var(--border);
    padding: 6px 8px;
  }
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
  }
  .lib {
    max-width: 420px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  button {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 4px 10px;
    font: inherit;
    cursor: pointer;
  }
</style>
