<script lang="ts">
  // Several songs at once (a playlist, or whatever is selected): make them all
  // use Rekordbox's, Engine DJ's or OpenCrate's own cues and grid. Songs the
  // chosen library has no version of are left as they are; nothing is deleted.
  import { onMount } from "svelte";
  import { getSettings } from "$lib/api";
  import {
    versionsBatchChoose,
    versionsBatchOverview,
    type BatchKind,
    type BatchOverview,
    type BatchReport,
    type VersionKind,
    type VersionPrefer,
  } from "./api";

  interface Props {
    trackIds: number[];
    onclose: () => void;
  }
  let { trackIds, onclose }: Props = $props();

  let overview: BatchOverview | null = $state(null);
  let error = $state("");
  let busy = $state(false);
  /** What to do per kind: "" = leave as is. */
  let cues: VersionPrefer | "" = $state("");
  let grid: VersionPrefer | "" = $state("");
  let place: "stick" | "computer" = $state("computer");
  let discard = $state(false);
  let done: { kind: VersionKind; report: BatchReport }[] | null = $state(null);

  onMount(async () => {
    try {
      overview = await versionsBatchOverview(trackIds);
      place = (await getSettings()).versions_place;
    } catch (e) {
      error = String(e);
    }
  });

  const label = (k: VersionKind) => (k === "cues" ? "cues and loops" : "beatgrid");
  const count = (kind: BatchKind, p: VersionPrefer, songs: number) => (p === "own" ? songs : p === "rekordbox" ? kind.rekordbox : kind.engine);
  /** Songs edited in the player that choosing a library's version would change. */
  const edited = $derived.by(() => {
    const o = overview;
    if (!o) return 0;
    let n = 0;
    if (cues !== "" && cues !== "own") n += o.cues.edited;
    if (grid !== "" && grid !== "own") n += o.grid.edited;
    return n;
  });

  async function apply() {
    if (!overview) return;
    busy = true;
    error = "";
    done = null;
    try {
      const out: { kind: VersionKind; report: BatchReport }[] = [];
      if (cues) out.push({ kind: "cues", report: await versionsBatchChoose(trackIds, "cues", cues, place, discard) });
      if (grid) out.push({ kind: "grid", report: await versionsBatchChoose(trackIds, "grid", grid, place, discard) });
      done = out;
      window.dispatchEvent(new Event("krate:tracks-changed"));
      overview = await versionsBatchOverview(trackIds);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose} onkeydown={(e) => e.key === "Escape" && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Cues and grid versions for several songs" tabindex="-1"
    onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
    <header>
      <div>
        <h2>Cues &amp; grid versions</h2>
        <p class="muted small">
          {#if overview}{overview.songs} of the {trackIds.length} selected tracks are songs in OpenCrate's own library.{:else}Looking…{/if}
          Songs the chosen library has no version of stay as they are. Nothing is deleted.
        </p>
      </div>
      <button class="close" onclick={onclose} aria-label="Close">✕</button>
    </header>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if overview && overview.songs}
      {#each [["cues", "Cues and loops", overview.cues], ["grid", "Beatgrid", overview.grid]] as const as [kind, title, stat] (kind)}
        <h3>{title}</h3>
        <div class="choices">
          {#each [["", "Leave as they are"], ["rekordbox", "Use Rekordbox's"], ["engine", "Use Engine DJ's"], ["own", "Use OpenCrate's own"]] as const as [value, name] (value)}
            <label class="chip" class:on={(kind === "cues" ? cues : grid) === value}>
              {#if kind === "cues"}
                <input type="radio" name="cues" {value} bind:group={cues} />
              {:else}
                <input type="radio" name="grid" {value} bind:group={grid} />
              {/if}
              {name}
              {#if value}<span class="muted small">{count(stat, value, overview.songs)} of {overview.songs}</span>{/if}
            </label>
          {/each}
        </div>
      {/each}
      <h3>When a song has both a stick's and this computer's version</h3>
      <div class="choices">
        <label class="chip" class:on={place === "computer"}><input type="radio" name="place" value="computer" bind:group={place} /> This computer's</label>
        <label class="chip" class:on={place === "stick"}><input type="radio" name="place" value="stick" bind:group={place} /> The stick's</label>
      </div>
      {#if edited}
        <label class="edits">
          <input type="checkbox" bind:checked={discard} />
          <span>
            Also change songs whose cues or grid you edited in OpenCrate's player ({edited} of them); those edits are forgotten.
          </span>
        </label>
      {/if}
      {#if done}
        {#each done as d}
          <p class="ok small">
            {label(d.kind)}: {d.report.changed} songs changed{d.report.no_version ? `, ${d.report.no_version} have no such version` : ""}{d.report.kept_edits ? `, ${d.report.kept_edits} kept for your edits` : ""}.
          </p>
        {/each}
      {/if}
      <footer>
        <button class="primary" onclick={apply} disabled={busy || (!cues && !grid)}>{busy ? "Applying…" : `Apply to ${overview.songs} songs`}</button>
      </footer>
    {:else if overview}
      <p class="muted">None of the selected tracks are songs in OpenCrate's own library.</p>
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
    margin: 0 0 4px;
    font-size: 16px;
  }
  h3 {
    margin: 14px 0 6px;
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
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: 16px;
    cursor: pointer;
  }
  .chip.on {
    border-color: var(--accent);
    background: var(--hover);
  }
  .edits {
    display: flex;
    gap: 8px;
    margin-top: 12px;
    font-size: 12px;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    margin-top: 14px;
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
  .ok {
    font-weight: 600;
  }
</style>
