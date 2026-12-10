<script lang="ts">
  // Setup step: automatic analysis and how keys are written.
  import { onMount } from "svelte";
  import type { SetupStepProps } from "$lib/features/types";
  import { ui } from "$lib/ui.svelte";
  import { analysisGetSettings, analysisSetSettings, type AnalysisSettings } from "./api";

  let { settings, save }: SetupStepProps = $props();

  const NOTATIONS = [
    ["original", "As stored"],
    ["sharps", "Sharps (C#m)"],
    ["flats", "Flats (Dbm)"],
    ["open", "Open Key (12m)"],
    ["camelot", "Camelot (12A)"],
  ];
  let cfg = $state<AnalysisSettings | null>(null);
  let error = $state("");

  onMount(async () => {
    try {
      cfg = await analysisGetSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function setAuto(auto: boolean) {
    if (!cfg) return;
    const next = { ...cfg, auto };
    try {
      await analysisSetSettings(next);
      cfg = next;
    } catch (e) {
      error = String(e);
    }
  }
  function setNotation(key_notation: string) {
    ui.keyNotation = key_notation;
    save({ ...settings, key_notation });
  }
</script>

{#if error}<p class="banner error">{error}</p>{/if}
<section>
  {#if cfg}
    <label class="option first">
      <input type="checkbox" checked={cfg.auto} onchange={(e) => setAuto(e.currentTarget.checked)} />
      <span>
        <b>Analyse new songs by themselves</b>
        <span class="desc">Finds tempo, beatgrid and key in the background for songs added to OpenCrate. It uses a fair bit of the processor and pauses on battery.</span>
      </span>
    </label>
  {/if}
  <div class="field">
    <b>Show keys as</b>
    <select value={settings.key_notation} onchange={(e) => setNotation(e.currentTarget.value)}>
      {#each NOTATIONS as [id, label] (id)}<option value={id}>{label}</option>{/each}
    </select>
  </div>
</section>
