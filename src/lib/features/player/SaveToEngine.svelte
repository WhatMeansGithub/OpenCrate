<script lang="ts">
  // Save a track's cues and beatgrid edited in Krate into Engine DJ:
  // preview first, then write (Engine's library is backed up first).
  import { onMount } from "svelte";
  import { refreshSources } from "$lib/api";
  import { engineEditsApply, engineEditsPreview, type EditsSummary, type EnginePreview } from "./api";

  interface Props {
    trackId: number;
    title: string;
    onclose: () => void;
  }
  let { trackId, title, onclose }: Props = $props();

  let preview = $state<EnginePreview | null>(null);
  let error = $state("");
  let saving = $state(false);
  let done = $state<EditsSummary | null>(null);

  onMount(async () => {
    try {
      preview = await engineEditsPreview(trackId);
    } catch (e) {
      error = String(e);
    }
  });

  async function save() {
    if (!preview) return;
    saving = true;
    error = "";
    try {
      done = await engineEditsApply(trackId, preview.summary);
      // Krate's copy of the Engine library picks the change up.
      void refreshSources().catch(() => {});
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }
  const grid = { unchanged: "unchanged", added: "added", replaced: "replaced" } as const;
  const s = $derived(preview?.summary);
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !saving && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={() => !saving && onclose()}>
  <div class="dialog" role="dialog" tabindex="-1" aria-modal="true" aria-label="Save to Engine DJ" onclick={(e) => e.stopPropagation()}>
    <h3>Save to Engine DJ</h3>
    <p class="muted">“{title}”: hot cues and beatgrid edited in Krate.</p>

    {#if error}
      <p class="banner error">{error}</p>
    {/if}
    {#if done}
      <p class="banner ok">
        Saved. Engine DJ shows the new cues and grid next time it opens this track. A backup of the Engine library was
        made first; restore it from Backups if needed.
      </p>
    {:else if !preview && !error}
      <p class="muted">Checking the Engine library…</p>
    {:else if s}
      {#if s.not_in_library.length}
        <p class="banner warn">This track isn't in your Engine DJ library ({preview?.library}). Add it there (or sync it) first.</p>
      {:else if s.not_analysed.length}
        <p class="banner warn">Engine DJ hasn't analysed this track yet. Load it in Engine once, then save again.</p>
      {:else if s.tracks.length === 0}
        <p class="banner info">Engine DJ already has exactly these cues and this grid. Nothing to save.</p>
      {:else}
        {#each s.tracks as t (t.location)}
          <ul class="changes">
            <li>Hot cues: {t.hot_cues_before} → {t.hot_cues_after} (Krate's hot cues replace Engine's)</li>
            <li>Beatgrid: {grid[t.beatgrid]}</li>
          </ul>
        {/each}
        {#if s.memory_cues_skipped}
          <p class="muted small">{s.memory_cues_skipped} memory cue{s.memory_cues_skipped === 1 ? "" : "s"} not saved: Engine DJ has no memory cues (they stay in Krate).</p>
        {/if}
        {#if s.mp3_offsets_estimated}
          <p class="muted small">MP3: positions are shifted for Engine's way of counting the start of the file.</p>
        {/if}
        <p class="muted small">Engine DJ must be closed. Its library is backed up first.</p>
      {/if}
    {/if}

    <footer>
      {#if done}
        <button class="primary" onclick={onclose}>Done</button>
      {:else}
        <button onclick={onclose} disabled={saving}>Cancel</button>
        <button class="primary" onclick={save} disabled={saving || !s || s.tracks.length === 0}>
          {saving ? "Saving…" : "Save to Engine DJ"}
        </button>
      {/if}
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.5);
    padding: 24px;
  }
  .dialog {
    width: min(480px, 100%);
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 18px;
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5);
    font-size: 13px;
  }
  h3 {
    margin: 0 0 4px;
    font-size: 15px;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
  }
  .changes {
    margin: 10px 0;
    padding-left: 18px;
    line-height: 1.6;
  }
  .banner {
    padding: 8px 10px;
    border-radius: 6px;
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .banner.warn,
  .banner.info {
    background: var(--accent-bg);
  }
  .banner.ok {
    background: var(--ok-bg);
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  button {
    font: inherit;
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    cursor: pointer;
  }
  button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-text);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
</style>
