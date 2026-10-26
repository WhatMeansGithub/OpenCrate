<script lang="ts">
  // Songs OpenCrate's own library holds more than once: tick the ones to
  // merge and pick the copy to keep. The kept song takes over the others'
  // playlist places and every version of their cues and grids; the other
  // tracks leave OpenCrate's library, their audio files stay where they are.
  import { onMount } from "svelte";
  import { versionsDuplicates, versionsMerge, type DuplicateGroup, type MergeReport } from "./api";

  interface Props {
    onclose: () => void;
  }
  let { onclose }: Props = $props();

  let groups: DuplicateGroup[] = $state([]);
  let loading = $state(true);
  let error = $state("");
  let busy = $state(false);
  let done: MergeReport | null = $state(null);
  /** Group index → the copy to keep (an id), and whether the group is ticked. */
  let keep: Record<number, number> = $state({});
  let ticked: Record<number, boolean> = $state({});

  async function load() {
    loading = true;
    try {
      groups = await versionsDuplicates();
      keep = Object.fromEntries(groups.map((g, i) => [i, g.keep]));
      // The same file by content: ticked. Same name only: look first.
      ticked = Object.fromEntries(groups.map((g, i) => [i, g.certainty === "sure"]));
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  onMount(load);

  const chosen = $derived(groups.map((_, i) => i).filter((i) => ticked[i]));
  const name = (t: { artist: string; title: string }) => (t.artist ? `${t.artist} – ${t.title}` : t.title);
  const size = (n: number | null) => (n ? `${(n / 1e6).toFixed(1)} MB` : "");

  async function merge() {
    busy = true;
    error = "";
    try {
      done = await versionsMerge(
        chosen.map((i) => ({ keep: keep[i], remove: groups[i].tracks.map((t) => t.id).filter((id) => id !== keep[i]) })),
      );
      window.dispatchEvent(new Event("krate:libraries-changed"));
      await load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose} onkeydown={(e) => e.key === "Escape" && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Merge duplicate songs" tabindex="-1"
    onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
    <header>
      <div>
        <h2>Merge duplicate songs</h2>
        <p class="muted small">
          Songs OpenCrate's own library holds more than once. Merging keeps one copy; it takes over the others' playlist places and every version of their cues and
          grids. Audio files are never deleted or moved.
        </p>
      </div>
      <button class="close" onclick={onclose} aria-label="Close">✕</button>
    </header>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if done}
      <p class="ok">Merged {done.songs} songs: {done.removed} duplicate tracks left OpenCrate's library, {done.playlists} playlists updated.</p>
    {/if}
    {#if loading}
      <p class="muted">Looking…</p>
    {:else if !groups.length}
      <p class="muted">No songs are in OpenCrate's own library more than once.</p>
    {:else}
      <ul class="groups">
        {#each groups as g, i (i)}
          <li>
            <label class="head">
              <input type="checkbox" bind:checked={ticked[i]} />
              <b>{name(g.tracks[0])}</b>
              <span class="muted small">{g.tracks.length} copies</span>
              {#if g.certainty !== "sure"}<span class="warn-text small">same name, different files: look first</span>{/if}
            </label>
            <ul class="copies">
              {#each g.tracks as t (t.id)}
                <li>
                  <label>
                    <input type="radio" name={`keep-${i}`} value={t.id} bind:group={keep[i]} />
                    <span class="path" title={t.location}>{t.location}</span>
                    <span class="muted small">{size(t.file_size_bytes)}{t.playlists ? ` · in ${t.playlists} playlist${t.playlists === 1 ? "" : "s"}` : ""}</span>
                    {#if !t.exists}<span class="warn-text small">file missing</span>{/if}
                  </label>
                </li>
              {/each}
            </ul>
          </li>
        {/each}
      </ul>
      <footer>
        <span class="muted small">The selected radio is the copy kept. Your Settings say whose cues and grid a merged song uses.</span>
        <button class="primary" onclick={merge} disabled={busy || !chosen.length}>
          {busy ? "Merging…" : `Merge ${chosen.length} ${chosen.length === 1 ? "song" : "songs"}`}</button>
      </footer>
    {/if}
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
    width: min(720px, calc(100vw - 32px));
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
    margin: 0 0 4px;
    font-size: 16px;
  }
  p {
    margin: 4px 0;
  }
  .close {
    border: none;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 14px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .groups > li {
    margin: 10px 0;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .head,
  .copies label {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
  .copies {
    margin: 6px 0 0 22px;
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 12px;
  }
  .primary {
    padding: 8px 20px;
    border: none;
    border-radius: 3px;
    background: var(--accent);
    color: var(--accent-text);
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .small {
    font-size: 12px;
  }
  .muted {
    color: var(--muted);
  }
  .warn-text {
    color: var(--warn-text, var(--warn));
  }
  .ok {
    color: var(--ok, inherit);
    font-weight: 600;
  }
</style>
