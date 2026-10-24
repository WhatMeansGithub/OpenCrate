<script lang="ts">
  // History of tag changes OpenCrate wrote into audio files (one entry per
  // Apply), with undo. Each file was backed up before it was changed.
  import { track } from "$lib/status.svelte";
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { type ChangeSet, type Field } from "$lib/api";
import { appliedEntries, beforeText } from "$lib/api";
import { listChangeSets, undoChangeSet } from "$lib/features/backups/api";

  interface Props {
    /** Called after an undo, so imported libraries can refresh. */
    onchanged: () => void;
  }
  let { onchanged }: Props = $props();

  let sets: ChangeSet[] = $state([]);
  let loading = $state(true);
  let selectedDir: string | null = $state(null);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let filter = $state("");

  const selected = $derived(sets.find((s) => s.dir === selectedDir) ?? null);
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
      sets = await listChangeSets();
      if (!selected) selectedDir = sets[0]?.dir ?? null;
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
    {:else if sets.length === 0}
      <p class="muted">No tag changes yet. They appear here after you apply fixes in Tidy.</p>
    {/if}
    <ul>
      {#each sets as s (s.dir)}
        <li>
          <button class:on={s.dir === selectedDir} onclick={() => (selectedDir = s.dir)}>
            <span class="top">
              <span class="name">{s.label}</span>
              {#if s.undone_at}<span class="badge undone">Undone</span>{:else if s.stopped}<span class="badge undone">Stopped early</span>{/if}
            </span>
            <span class="line">{when(s)} · {appliedEntries(s).length} files</span>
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
          <h2>{selected.label}</h2>
          <dl>
            <dt>When</dt><dd>{when(selected)}</dd>
            <dt>Files</dt><dd>{appliedEntries(selected).length} changed{selected.entries.length > appliedEntries(selected).length ? `, ${selected.entries.length - appliedEntries(selected).length} failed` : ""}</dd>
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
