<script lang="ts">
  // Settings → Analysis: whether OpenCrate analyses tracks by itself.
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { power } from "$lib/power.svelte";
  import { analysisGetSettings, analysisHardware, analysisSetSettings, type AnalysisHardware, type AnalysisSettings } from "./api";

  let {}: SettingsPageProps = $props();
  let current = $state<AnalysisSettings | null>(null);
  let error = $state("");
  // One analysis process uses about this much memory (measured: 0.8 GB).
  const GB_EACH = 0.8;
  let hardware = $state<AnalysisHardware | null>(null);
  const choices = $derived(Array.from({ length: hardware?.max ?? 4 }, (_, i) => i + 1));

  onMount(async () => {
    try {
      hardware = await analysisHardware();
      current = await analysisGetSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function save(next: AnalysisSettings) {
    try {
      await analysisSetSettings(next);
      current = next;
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>Analysis</h3>
<section>
  <p class="desc first">OpenCrate listens to the tracks in its own library to find their tempo, beatgrid and key, in the background.</p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if current}
    <label class="option">
      <input type="checkbox" checked={current.auto} onchange={(e) => current && save({ ...current, auto: e.currentTarget.checked })} />
      <span>
        <b>Analyse tracks automatically</b>
        <span class="desc">When tracks are added to OpenCrate, and when it starts. Off: nothing is analysed until you right-click a track → <b>Analyze</b>, which always works. The ✕ in the status bar stops a running analysis.</span>
      </span>
    </label>
    <label class="option">
      <input type="checkbox" checked={current.pause_on_battery} disabled={!current.auto} onchange={(e) => current && save({ ...current, pause_on_battery: e.currentTarget.checked })} />
      <span>
        <b>Wait for the power adapter</b>
        <span class="desc">Pauses automatic analysis while the computer runs on battery (it's heavy work) and carries on when it's plugged in. Tracks you pick with Analyze are always analysed.{#if !power.has_battery} This computer has no battery.{/if}</span>
      </span>
    </label>
    <label class="option">
      <span class="grow">
        <b>Songs analysed at once</b>
        <span class="desc">
          Each one uses about {GB_EACH} GB of memory while it runs, so {current.workers} at once is about
          {(current.workers * GB_EACH).toFixed(1)} GB.
          {#if hardware}
            This computer has {hardware.fast_cores} fast {hardware.fast_cores === 1 ? "core" : "cores"}{hardware.memory_gb
              ? ` and ${Math.round(hardware.memory_gb)} GB of memory`
              : ""}, so about {hardware.recommended} at once is a good start (at most {hardware.max}).
          {/if}
          More at once helps up to about the number of fast cores; beyond that it stops helping and can even be slower
          (in a test on a 4-fast-core Mac, 4 at once was about 2× faster, 8 was slower than 1). If there isn't enough free
          memory when analysis starts, OpenCrate uses fewer. Lower it if you play out of Rekordbox or Engine DJ while
          OpenCrate analyses.
        </span>
      </span>
      <select value={current.workers} onchange={(e) => current && save({ ...current, workers: Number(e.currentTarget.value) })}>
        {#each choices as n}<option value={n}>{n}</option>{/each}
      </select>
    </label>
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</section>
