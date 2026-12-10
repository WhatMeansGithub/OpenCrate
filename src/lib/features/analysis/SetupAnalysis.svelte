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
  const RANGES = ["auto", "58-115", "68-135", "78-155", "88-175", "98-195"];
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
    <b>BPM range</b>
    <span class="desc">A tempo that could be read two ways (70 or 140) is put into this range.</span>
    <select value={settings.bpm_range} onchange={(e) => save({ ...settings, bpm_range: e.currentTarget.value })}>
      {#each RANGES as r (r)}<option value={r}>{r === "auto" ? "Auto" : r.replace("-", " - ")}</option>{/each}
    </select>
  </div>
  <div class="field">
    <b>Show keys as</b>
    <select value={settings.key_notation} onchange={(e) => setNotation(e.currentTarget.value)}>
      {#each NOTATIONS as [id, label] (id)}<option value={id}>{label}</option>{/each}
    </select>
  </div>
</section>
