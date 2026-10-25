<script lang="ts">
  // Settings → Analysis: whether OpenCrate analyses tracks by itself.
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { power } from "$lib/power.svelte";
  import { analysisGetSettings, analysisSetSettings, type AnalysisSettings } from "./api";

  let {}: SettingsPageProps = $props();
  let current = $state<AnalysisSettings | null>(null);
  let error = $state("");

  onMount(async () => {
    try {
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
  <p class="desc first">OpenCrate listens to the tracks in its own library to find their tempo, beatgrid and key, one at a time in the background.</p>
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
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</section>
