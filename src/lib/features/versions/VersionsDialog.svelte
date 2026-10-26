<script lang="ts">
  // One song: every version of its cues and loops, beatgrid and track info
  // OpenCrate holds (OpenCrate's own, Rekordbox's, Engine DJ's, each stick's)
  // and which one the song uses. Choosing applies at once.
  import { ask } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";
  import { versionsChoose, versionsSong, type SongVersions, type VersionItem, type VersionKind } from "./api";

  interface Props {
    trackId: number;
    onclose: () => void;
  }
  let { trackId, onclose }: Props = $props();

  let song: SongVersions | null = $state(null);
  let error = $state("");

  async function load() {
    try {
      song = await versionsSong(trackId);
    } catch (e) {
      error = String(e);
    }
  }
  onMount(load);

  async function choose(kind: VersionKind, item: VersionItem) {
    if (!song || item.chosen) return;
    error = "";
    const edited = kind === "cues" ? song.edited_cues : song.edited_grid;
    let discard = false;
    if (item.origin && edited) {
      discard = await ask(
        `You edited this song's ${kind === "cues" ? "cues or loops" : "beatgrid"} in OpenCrate's player, and those edits come before any library's version.\n\nUse ${item.label}'s version instead and forget your edits?`,
        { title: "Forget your edits?", kind: "warning" },
      );
      if (!discard) return;
    }
    try {
      await versionsChoose(trackId, kind, item.origin, discard);
      await load();
      window.dispatchEvent(new Event("krate:tracks-changed"));
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose} onkeydown={(e) => e.key === "Escape" && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Cues and grid versions" tabindex="-1"
    onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
    <header>
      <div>
        <h2>Cues &amp; grid versions</h2>
        {#if song}<p class="muted">{song.artist ? `${song.artist} – ` : ""}{song.title}</p>{/if}
      </div>
      <button class="close" onclick={onclose} aria-label="Close">✕</button>
    </header>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if song}
      <p class="muted small">
        OpenCrate keeps every library's version of this song. Pick the one to use; nothing is deleted, and you can switch back any time.
      </p>
      {#each [["cues", "Cues and loops", song.cues], ["grid", "Beatgrid", song.grid]] as const as [kind, title, items] (kind)}
        <h3>{title}</h3>
        <ul>
          {#each items as item (item.origin ? `${item.origin.kind}:${item.origin.key}` : "own")}
            <li>
              <label class:on={item.chosen}>
                <input type="radio" name={kind} checked={item.chosen} onchange={() => choose(kind, item)} />
                <span class="what"><b>{item.label}</b><span class="muted small">{item.summary}</span></span>
                {#if item.captured_at}<span class="muted small when">{item.captured_at.slice(0, 10)}</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
        {#if kind === "cues" && song.edited_cues}<p class="small warn-text">Edited in OpenCrate's player: those edits apply first.</p>{/if}
        {#if kind === "grid" && song.edited_grid}<p class="small warn-text">Edited in OpenCrate's player: those edits apply first.</p>{/if}
      {/each}
      {#if song.info.length}
        <h3>Track info <span class="muted small">(kept, to look at)</span></h3>
        <ul>
          {#each song.info as item (item.label)}
            <li class="info"><b>{item.label}</b> <span class="muted small">{item.summary}</span></li>
          {/each}
        </ul>
      {/if}
    {:else if !error}
      <p class="muted">Loading…</p>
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
    width: min(560px, calc(100vw - 32px));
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
    margin: 0;
    font-size: 16px;
  }
  h3 {
    margin: 16px 0 6px;
    font-size: 13px;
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
    display: grid;
    gap: 4px;
  }
  label {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    cursor: pointer;
  }
  label.on {
    border-color: var(--accent);
    background: var(--hover);
  }
  .what {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .when {
    white-space: nowrap;
  }
  .info {
    padding: 2px 4px;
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
</style>
