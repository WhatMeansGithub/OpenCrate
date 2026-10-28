<script lang="ts">
  // Edit the info of one track, or of several at once: a field left alone
  // keeps each track's own value; one that was typed in (or cleared) is set
  // on all of them.
  import { onMount } from "svelte";
  import { flash } from "$lib/status.svelte";
  import { trackEditGet, trackEditSave, type EditField, type InfoChange, type TrackInfo } from "./api";

  interface Props {
    trackIds: number[];
    onclose: () => void;
    /** Called after something was written. */
    onsaved: () => Promise<void> | void;
  }
  let { trackIds, onclose, onsaved }: Props = $props();

  const FIELDS: { id: EditField; label: string; wide?: boolean }[] = [
    { id: "title", label: "Title", wide: true },
    { id: "artist", label: "Artist", wide: true },
    { id: "album", label: "Album" },
    { id: "genre", label: "Genre" },
    { id: "label", label: "Label" },
    { id: "remixer", label: "Remixer" },
    { id: "year", label: "Year" },
    { id: "comment", label: "Comment", wide: true },
  ];

  let infos: TrackInfo[] = $state([]);
  let values: Record<EditField, string> = $state({ title: "", artist: "", album: "", genre: "", label: "", remixer: "", comment: "", year: "" });
  /** Fields the person changed. */
  let dirty: Record<EditField, boolean> = $state({ title: false, artist: false, album: false, genre: false, label: false, remixer: false, comment: false, year: false });
  /** Fields where the tracks differ (shown as "Multiple values" until typed in). */
  let mixed: Record<EditField, boolean> = $state({ title: false, artist: false, album: false, genre: false, label: false, remixer: false, comment: false, year: false });
  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let failed: string[] = $state([]);

  const text = (i: TrackInfo, f: EditField) => (f === "year" ? (i.year ?? "").toString() : i[f]);

  onMount(async () => {
    try {
      infos = await trackEditGet(trackIds);
      for (const f of FIELDS) {
        const all = new Set(infos.map((i) => text(i, f.id)));
        mixed[f.id] = all.size > 1;
        values[f.id] = all.size === 1 ? [...all][0] : "";
      }
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  });

  const readOnly = $derived(infos.some((i) => i.source_kind.includes("usb") || i.source_kind === "rekordbox_xml"));
  const changed = $derived(FIELDS.filter((f) => dirty[f.id]));
  const title = $derived(infos.length === 1 ? (infos[0].artist ? `${infos[0].artist} – ${infos[0].title}` : infos[0].title) : `${infos.length} tracks`);

  async function save() {
    busy = true;
    error = "";
    failed = [];
    const changes: InfoChange[] = changed.map((f) => ({ field: f.id, value: values[f.id].trim() }));
    try {
      const r = await trackEditSave(trackIds, changes);
      failed = r.failed;
      if (r.changed) {
        await onsaved();
        flash(`${r.changed} track${r.changed === 1 ? "" : "s"} changed. You can undo this in the Backups tab.`, 8000);
      }
      if (!r.failed.length) onclose();
      else error = `${r.failed.length} couldn't be changed`;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onclose();
    else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && changed.length && !busy && !readOnly) void save();
  }
</script>

<svelte:window onkeydown={key} />
<div class="backdrop" role="presentation" onclick={onclose}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Edit info" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
    <header>
      <div>
        <h2>Edit info</h2>
        <p class="muted">{title}</p>
      </div>
      <button class="close" onclick={onclose} aria-label="Close">✕</button>
    </header>

    {#if loading}
      <p class="muted">Loading…</p>
    {:else}
      {#if readOnly}
        <p class="banner">These songs come from a USB stick or a Rekordbox XML export: they're copies. Edit the song in the library on this computer, then export again.</p>
      {/if}
      <div class="grid">
        {#each FIELDS as f (f.id)}
          <label class:wide={f.wide}>
            <span>{f.label}</span>
            {#if f.id === "comment"}
              <textarea rows="2" disabled={readOnly} placeholder={mixed[f.id] && !dirty[f.id] ? "Multiple values" : ""} bind:value={values[f.id]} oninput={() => (dirty[f.id] = true)}></textarea>
            {:else}
              <input
                type="text"
                inputmode={f.id === "year" ? "numeric" : undefined}
                disabled={readOnly}
                placeholder={mixed[f.id] && !dirty[f.id] ? "Multiple values" : ""}
                bind:value={values[f.id]}
                oninput={() => (dirty[f.id] = true)}
              />
            {/if}
            {#if dirty[f.id]}<span class="mark" title="Will be changed">changed</span>{/if}
          </label>
        {/each}
      </div>
      <p class="muted small">
        Saved into the audio file{infos.length === 1 ? "" : "s"}, Engine DJ and Rekordbox (if they have {infos.length === 1 ? "it" : "them"}; Settings decide whether Rekordbox is written), each backed up first. Rekordbox and Engine DJ must be closed.
        Undo from the Backups tab.
      </p>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}
    {#if failed.length}<ul class="error small">{#each failed as f}<li>{f}</li>{/each}</ul>{/if}

    <footer>
      <button class="second" onclick={onclose}>Cancel</button>
      <button class="primary" onclick={save} disabled={busy || loading || readOnly || !changed.length}>
        {busy ? "Saving…" : changed.length ? `Save ${changed.length} change${changed.length === 1 ? "" : "s"}` : "Save"}
      </button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.5);
  }
  .dialog {
    width: min(640px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    padding: 16px 20px 20px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
  }
  h2 {
    margin: 0 0 2px;
    font-size: 16px;
  }
  p {
    margin: 4px 0;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
  }
  .close {
    border: none;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 14px;
  }
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px 14px;
    margin: 12px 0;
  }
  label {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 12px;
    color: var(--muted);
  }
  label.wide {
    grid-column: 1 / -1;
  }
  input,
  textarea {
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    resize: vertical;
  }
  input:focus,
  textarea:focus {
    outline: none;
    border-color: var(--accent);
  }
  .mark {
    position: absolute;
    top: 0;
    right: 0;
    font-size: 11px;
    color: var(--accent);
  }
  .banner {
    padding: 8px 10px;
    border: 1px solid var(--warn-border);
    border-radius: 6px;
    background: var(--warn-bg);
    color: var(--warn-text);
  }
  .error {
    color: var(--warn);
  }
  ul.error {
    margin: 4px 0;
    padding-left: 18px;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  button.primary,
  button.second {
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid var(--border);
    cursor: pointer;
    font: inherit;
  }
  button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: white;
  }
  button.primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button.second {
    background: var(--panel);
    color: var(--text);
  }
</style>
