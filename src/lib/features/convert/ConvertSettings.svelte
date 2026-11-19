<script lang="ts">
  // Settings → Convert: the default format and whether libraries switch to the new files.
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { convertSettings, convertSettingsSet, FORMATS, type ConvertSettings } from "./api";

  let {}: SettingsPageProps = $props();

  let cfg = $state<ConvertSettings | null>(null);
  let error = $state("");

  onMount(async () => {
    try {
      cfg = await convertSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function save(next: ConvertSettings) {
    error = "";
    try {
      await convertSettingsSet(next);
      cfg = next;
      window.dispatchEvent(new CustomEvent("krate:convert-settings-changed", { detail: next }));
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>Convert</h3>
<section>
  {#if cfg}
    {@const c = cfg}
    <div class="field">
      <b>Default format</b>
      <p class="desc">
        Used by “Convert to …” in the track menu. Files are never upconverted: a lossy file (MP3, AAC) is never made
        lossless or given a higher bitrate.
      </p>
      <select value={c.format} onchange={(e) => save({ ...c, format: e.currentTarget.value as ConvertSettings["format"] })}>
        {#each FORMATS as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
      </select>
    </div>
    <label class="option">
      <input type="checkbox" checked={c.auto_convert} onchange={(e) => save({ ...c, auto_convert: e.currentTarget.checked })} />
      <span>
        <b>Convert new songs automatically when they are added to OpenCrate</b>
        <span class="desc">Drag in some FLAC files and they become the default format, then get analysed. Songs that can't be converted without losing quality are added as they are.</span>
      </span>
    </label>
    <label class="option">
      <input type="checkbox" checked={c.switch_libraries} onchange={(e) => save({ ...c, switch_libraries: e.currentTarget.checked })} />
      <span>
        <b>Switch libraries to the converted file (OpenCrate, Rekordbox, Engine DJ; backed up, undoable)</b>
      </span>
    </label>
  {:else if !error}
    <p class="desc">Loading…</p>
  {/if}
  {#if error}<p class="desc" role="alert">{error}</p>{/if}
</section>

<style>
  .field { display: block; padding: 0.25rem 0 0.75rem; }
  .field .desc { margin: 0.25rem 0 0.5rem; max-width: 60ch; }
</style>
