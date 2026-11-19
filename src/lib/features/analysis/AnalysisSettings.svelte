<script lang="ts">
  // Settings → Analysis: whether OpenCrate analyses tracks by itself.
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { power } from "$lib/power.svelte";
  import { getSettings, setSettings } from "$lib/api";
  import { ui } from "$lib/ui.svelte";
  import { displayKey } from "$lib/keyNotation";
  import { track } from "$lib/status.svelte";
  import { analysisFindKeys, analysisFindKeysStop, analysisGetSettings, analysisHardware, analysisSetSettings, type AnalysisHardware, type AnalysisSettings } from "./api";

  let {}: SettingsPageProps = $props();
  let current = $state<AnalysisSettings | null>(null);
  let error = $state("");
  // One analysis process uses about this much memory (measured: 0.8 GB).
  const GB_EACH = 0.8;
  let hardware = $state<AnalysisHardware | null>(null);
  const choices = $derived(Array.from({ length: hardware?.max ?? 4 }, (_, i) => i + 1));

  // BPM range and key notation live in the general settings.
  const RANGES = ["auto", "58-115", "68-135", "78-155", "88-175", "98-195"];
  const NOTATIONS = [
    ["original", "As stored"],
    ["sharps", "Sharps (C#m)"],
    ["flats", "Flats (Dbm)"],
    ["open", "Open Key (12m)"],
    ["camelot", "Camelot (12A)"],
  ];
  let bpmRange = $state("auto");
  let keyNotation = $state("original");
  let keysNote = $state("");
  let findingKeys = $state(false);

  async function savePref(change: { bpm_range?: string; key_notation?: string }) {
    try {
      // Re-read so nothing saved elsewhere meanwhile is overwritten.
      const all = await getSettings();
      await setSettings({ ...all, ...change });
      if (change.bpm_range) bpmRange = change.bpm_range;
      if (change.key_notation) {
        keyNotation = change.key_notation;
        ui.keyNotation = change.key_notation;
      }
    } catch (e) {
      error = String(e);
    }
  }

  async function findKeys() {
    findingKeys = true;
    keysNote = "";
    try {
      const n = await track("Finding keys…", analysisFindKeys(), () => void analysisFindKeysStop());
      keysNote = n === 0 ? "No keys were found." : `Found ${n} ${n === 1 ? "key" : "keys"}.`;
    } catch (e) {
      error = String(e);
    } finally {
      findingKeys = false;
    }
  }

  onMount(async () => {
    try {
      const all = await getSettings();
      bpmRange = all.bpm_range;
      keyNotation = all.key_notation;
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
    <div class="field">
      <b>Songs analysed at once</b>
      <div>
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
      </div>
      <select value={current.workers} onchange={(e) => current && save({ ...current, workers: Number(e.currentTarget.value) })}>
        {#each choices as n}<option value={n}>{n}</option>{/each}
      </select>
    </div>
    <div class="field">
      <b>BPM range</b>
      <span class="desc">Where the analyser puts a tempo it could read two ways (70 or 140 BPM): it is halved or doubled into this range. Applies to tracks analysed from now on; use Analyze on a track to redo it. Auto leaves the tempo as the analyser heard it.</span>
      <select value={bpmRange} onchange={(e) => savePref({ bpm_range: e.currentTarget.value })}>
        {#each RANGES as r}<option value={r}>{r === "auto" ? "Auto" : r.replace("-", " - ")}</option>{/each}
      </select>
    </div>
    <div class="field">
      <b>Key notation</b>
      <span class="desc">How keys are shown in the track list and on the decks (C = {displayKey("C", keyNotation)}, Am = {displayKey("Am", keyNotation)}). Only the display changes; the keys stored in your libraries and files stay as they are.</span>
      <select value={keyNotation} onchange={(e) => savePref({ key_notation: e.currentTarget.value })}>
        {#each NOTATIONS as [id, label]}<option value={id}>{label}</option>{/each}
      </select>
    </div>
    <div class="field">
      <b>Tracks without a key</b>
      <span class="desc">Tracks analysed before key detection existed have no key. This listens to them again for the key only; their tempo and beatgrid are not touched. The ✕ in the status bar stops it.</span>
      <button class="secondary" disabled={findingKeys} onclick={findKeys}>Find missing keys</button>
      {#if keysNote}<span class="desc">{keysNote}</span>{/if}
    </div>
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</section>
