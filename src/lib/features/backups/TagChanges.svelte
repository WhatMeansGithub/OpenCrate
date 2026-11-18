<script lang="ts">
  // History of tag changes OpenCrate wrote into audio files (one entry per
  // Apply), with undo. Each file was backed up before it was changed.
  import { track } from "$lib/status.svelte";
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { type ChangeSet, type Field } from "$lib/api";
import { appliedEntries, beforeText } from "$lib/api";
import {
    artworkSets,
    deleteHistory,
    formatBytes,
    historySizes,
    listChangeSets,
    undoChangeSet,
    type ArtworkSetInfo,
  } from "$lib/features/backups/api";

  interface Props {
    /** Called after an undo, so imported libraries can refresh. */
    onchanged: () => void;
    /** Called with the total size of all undo records after each load. */
    onsized?: (bytes: number) => void;
  }
  let { onchanged, onsized }: Props = $props();

  let sets: ChangeSet[] = $state([]);
  let artSets: ArtworkSetInfo[] = $state([]);
  let sizes: Record<string, number> = $state({});
  let checked: string[] = $state([]);
  let loading = $state(true);
  let selectedDir: string | null = $state(null);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let filter = $state("");

  const selected = $derived(sets.find((s) => s.dir === selectedDir) ?? null);
  const selectedArt = $derived(artSets.find((s) => s.dir === selectedDir) ?? null);

  interface Row {
    dir: string;
    created_at: number;
    label: string;
    count: number;
    unit: string;
    undone: boolean;
    note: string;
  }
  /** Tidy tag changes and artwork changes together, newest first. */
  const rows = $derived<Row[]>(
    [
      ...sets.map((s) => ({
        dir: s.dir,
        created_at: s.created_at,
        label: s.label,
        count: appliedEntries(s).length,
        unit: "files",
        undone: !!s.undone_at,
        note: s.stopped && !s.undone_at ? "Stopped early" : "",
      })),
      ...artSets.map((s) => ({
        dir: s.dir,
        created_at: s.created_at,
        label: s.label,
        count: s.entries.length,
        unit: "covers",
        undone: !!s.undone_at,
        note: s.stopped && !s.undone_at ? "Stopped early" : "",
      })),
    ].sort((a, b) => b.created_at - a.created_at),
  );
  const rowWhen = (r: Row) => new Date(r.created_at * 1000).toLocaleString();
  const rowBytes = (r: Row) => sizes[r.dir] ?? 0;
  const totalBytes = $derived(rows.reduce((n, r) => n + rowBytes(r), 0));
  const undoneRows = $derived(rows.filter((r) => r.undone));
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  function toggle(dir: string) {
    checked = checked.includes(dir) ? checked.filter((d) => d !== dir) : [...checked, dir];
  }

  /** Ask, then delete these undo records through the delete_history command. */
  async function removeRecords(dirs: string[]) {
    const items = rows.filter((r) => dirs.includes(r.dir));
    if (items.length === 0) return;
    const bytes = items.reduce((n, r) => n + rowBytes(r), 0);
    const pending = items.filter((r) => !r.undone).length;
    const ok = await ask(
      `${plural(items.length, "undo record")} will be deleted for good, freeing ${formatBytes(bytes)}. The changes themselves stay, but you will no longer be able to undo them${pending < items.length ? ` (${items.length - pending} already undone)` : ""}. This can't be brought back.`,
      { title: "Delete undo records?", kind: "warning", okLabel: "Delete" },
    );
    if (!ok) return;
    busy = true;
    error = "";
    notice = "";
    try {
      const r = await track("Deleting undo records…", deleteHistory(items.map((i) => i.dir)));
      notice = `Deleted ${plural(r.removed, "record")}, freed ${formatBytes(r.freed_bytes)}.`;
      if (r.failed.length) error = `Couldn't delete: ${r.failed.join("; ")}`;
      checked = [];
      if (selectedDir && items.some((i) => i.dir === selectedDir)) selectedDir = null;
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  const fieldLabel: Record<Field, string> = {
    title: "Title",
    artist: "Artist",
    album: "Album",
    genre: "Genre",
    label: "Label",
    remixer: "Remixer",
    comment: "Comment",
    year: "Year",
  };
  const when = (s: ChangeSet) => new Date(s.created_at * 1000).toLocaleString();

  async function refresh() {
    try {
      [sets, artSets] = await Promise.all([listChangeSets(), artworkSets()]);
      const sz = await historySizes();
      sizes = Object.fromEntries(sz.map((x) => [x.dir, x.bytes]));
      onsized?.(sz.reduce((n, x) => n + x.bytes, 0));
      checked = checked.filter((d) => rows.some((r) => r.dir === d));
      if (!selected && !selectedArt) selectedDir = rows[0]?.dir ?? null;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  onMount(refresh);

  function shownEntries(s: ChangeSet) {
    const q = filter.trim().toLowerCase();
    return s.entries.filter(
      (e) => !q || e.display.toLowerCase().includes(q) || e.changes.some((c) => c.before.toLowerCase().includes(q) || c.after.toLowerCase().includes(q)),
    );
  }

  async function undo() {
    const s = selected;
    if (!s) return;
    const n = appliedEntries(s).length;
    const ok = await ask(
      `The ${n} file${n === 1 ? "" : "s"} changed on ${when(s)} will be restored exactly as they were${[s.rekordbox?.tracks_updated && "Rekordbox", s.engine?.tracks_updated && "Engine DJ"].filter(Boolean).length ? `, and ${[s.rekordbox?.tracks_updated && "Rekordbox", s.engine?.tracks_updated && "Engine DJ"].filter(Boolean).join(" and ")} get the old values back` : ""}. Files changed again since then can't be restored and will be listed.`,
      { title: "Undo these tag changes?", kind: "warning", okLabel: "Undo" },
    );
    if (!ok) return;
    busy = true;
    error = "";
    notice = "";
    try {
      const r = await track("Undoing tag changes…", undoChangeSet(s.dir));
      notice = `Restored ${r.files_restored} file${r.files_restored === 1 ? "" : "s"}.`;
      if (r.rekordbox?.error) notice += ` Rekordbox couldn't be updated (${r.rekordbox.error}); select the tracks there and choose Reload Tag.`;
      else if (r.rekordbox?.tracks_updated) notice += ` Rekordbox updated for ${r.rekordbox.tracks_updated} tracks.`;
      else if (!s.rekordbox) notice += " If Rekordbox has these tracks, select them there and choose Reload Tag.";
      if (r.engine?.error) notice += ` Engine DJ couldn't be updated: ${r.engine.error}`;
      else if (r.engine?.tracks_updated) notice += ` Engine DJ updated for ${r.engine.tracks_updated} tracks.`;
      if (r.failed.length) error = `Couldn't restore: ${r.failed.map(([t, why]) => `${t} (${why})`).join("; ")}`;
      await refresh();
      onchanged();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="manager">
  <aside>
    <p class="hint">Every time Tidy writes into your audio files. Each file was backed up first{sets[0] ? "" : ""}.</p>
    {#if loading}
      <p class="muted">Loading…</p>
    {:else if rows.length === 0}
      <p class="muted">No tag changes yet. They appear here after you apply fixes in Tidy.</p>
    {:else}
      <p class="summary">{plural(rows.length, "record")} · {formatBytes(totalBytes)}</p>
      <div class="bulk">
        <button class="small" disabled={busy || checked.length === 0} onclick={() => removeRecords(checked)}>
          Delete selected{checked.length ? ` (${checked.length})` : ""}…
        </button>
        <button class="small" disabled={busy || undoneRows.length === 0} onclick={() => removeRecords(undoneRows.map((r) => r.dir))}>
          Delete undone records…
        </button>
      </div>
    {/if}
    <ul>
      {#each rows as r (r.dir)}
        <li>
          <input type="checkbox" checked={checked.includes(r.dir)} onchange={() => toggle(r.dir)} aria-label="Select record" />
          <button class:on={r.dir === selectedDir} onclick={() => (selectedDir = r.dir)}>
            <span class="top">
              <span class="name">{r.label}</span>
              {#if r.undone}<span class="badge undone">Undone</span>{:else if r.note}<span class="badge undone">{r.note}</span>{/if}
            </span>
            <span class="line">{rowWhen(r)} · {r.count} {r.unit} · {formatBytes(rowBytes(r))}</span>
          </button>
        </li>
      {/each}
    </ul>
  </aside>

  <section>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if notice}<p class="banner ok">{notice}</p>{/if}
    {#if selectedArt}
      <header>
        <div>
          <h2>{selectedArt.label}</h2>
          <dl>
            <dt>When</dt><dd>{new Date(selectedArt.created_at * 1000).toLocaleString()}</dd>
            <dt>Covers</dt><dd>{selectedArt.entries.length}</dd>
            <dt>Disk use</dt><dd>{formatBytes(sizes[selectedArt.dir] ?? 0)}</dd>
          </dl>
          <p class="hint">
            {selectedArt.undone_at ? `Undone on ${new Date(selectedArt.undone_at * 1000).toLocaleString()}.` : "Artwork changes are undone in Tidy → Artwork."}
          </p>
        </div>
      </header>
    {:else if selected}
      <header>
        <div>
          <h2>{selected.label}</h2>
          <dl>
            <dt>When</dt><dd>{when(selected)}</dd>
            <dt>Files</dt><dd>{appliedEntries(selected).length} changed{selected.entries.length > appliedEntries(selected).length ? `, ${selected.entries.length - appliedEntries(selected).length} failed` : ""}</dd>
            <dt>Disk use</dt><dd>{formatBytes(sizes[selected.dir] ?? 0)}</dd>
            <dt>Backups</dt><dd>{selected.mode === "full" ? "full copies of each file" : "tags and artwork of each file (restores the exact original)"}</dd>
            <dt>Rekordbox</dt>
            <dd>
              {#if !selected.rekordbox}not written (use Reload Tag){:else if selected.rekordbox.error}not updated: {selected.rekordbox.error}{:else}{selected.rekordbox.tracks_updated} tracks updated{/if}
            </dd>
            <dt>Engine DJ</dt>
            <dd>
              {#if !selected.engine}not involved{:else if selected.engine.error}not updated: {selected.engine.error}{:else}{selected.engine.tracks_updated} tracks updated{/if}
            </dd>
          </dl>
        </div>
        {#if selected.undone_at}
          <span class="muted">Undone on {new Date(selected.undone_at * 1000).toLocaleString()}</span>
        {:else}
          <button class="danger" onclick={undo} disabled={busy}>{busy ? "Undoing…" : "Undo these changes"}</button>
        {/if}
      </header>

      <div class="filter"><input type="search" placeholder="Search tracks and values…" bind:value={filter} /></div>
      <ul class="entries">
        {#each shownEntries(selected).slice(0, 500) as e (e.location)}
          <li class:failed={!!e.error}>
            <div class="track" title={e.location}>{e.display}</div>
            {#if e.error}<div class="err">Not changed: {e.error}</div>{/if}
            {#each e.changes as c (c.field)}
              <div class="change">
                <span class="field">{fieldLabel[c.field]}</span>
                <span class="before">{beforeText(c)}</span>
                <span class="arrow">→</span>
                <span class="after">{c.after || "(empty)"}</span>
              </div>
            {/each}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</div>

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
    padding: 12px;
    overflow-y: auto;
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
  .bulk {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  aside button.small {
    display: inline-block;
    width: auto;
    padding: 3px 9px;
    font-size: 12px;
    border: 1px solid var(--border);
    color: var(--danger);
  }
  aside button.small:disabled {
    opacity: 0.5;
    cursor: default;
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
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .line {
    display: block;
    color: var(--muted);
    font-size: 12px;
    margin-top: 2px;
  }
  .badge {
    flex: none;
    padding: 1px 7px;
    border-radius: 9px;
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
  }
  .badge.undone {
    background: var(--border);
    color: var(--muted);
  }
  section {
    padding: 16px 24px;
    overflow-y: auto;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 6px;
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
  }
  .hint,
  .muted {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    margin: 0 0 6px;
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
  }
  .filter input {
    margin: 16px 0 8px;
    width: 280px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 5px 9px;
    font: inherit;
  }
  .entries {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .entries li {
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
  .entries li.failed .track {
    color: var(--muted);
  }
  .track {
    font-weight: 600;
    margin-bottom: 2px;
  }
  .err {
    color: var(--danger);
    font-size: 12px;
  }
  .change {
    display: grid;
    grid-template-columns: 70px minmax(0, 1fr) 16px minmax(0, 1fr);
    gap: 6px;
    padding: 1px 0;
  }
  .field {
    color: var(--muted);
    font-size: 12px;
  }
  .before {
    color: var(--before);
    text-decoration: line-through;
    text-decoration-color: var(--before-line);
    word-break: break-word;
  }
  .after {
    color: var(--ok);
    word-break: break-word;
  }
  .arrow {
    color: var(--muted);
  }
</style>
