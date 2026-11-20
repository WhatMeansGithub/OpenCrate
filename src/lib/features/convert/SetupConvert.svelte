<script lang="ts">
  // Setup step: the format "Convert to …" uses, and automatic conversion.
  import { onMount } from "svelte";
  import type { SetupStepProps } from "$lib/features/types";
  import { convertSettings, convertSettingsSet, FORMATS, type ConvertSettings } from "./api";

  let {}: SetupStepProps = $props();

  let cfg = $state<ConvertSettings | null>(null);
  let error = $state("");

  onMount(async () => {
    try {
      cfg = await convertSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function change(next: ConvertSettings) {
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

{#if error}<p class="banner error">{error}</p>{/if}
<section>
  {#if cfg}
    {@const c = cfg}
    <div class="field">
      <b>Default format</b>
      <p class="desc">Used by "Convert to …". A lossy file (MP3, AAC) is never made lossless or given a higher bitrate.</p>
      <select value={c.format} onchange={(e) => change({ ...c, format: e.currentTarget.value as ConvertSettings["format"] })}>
        {#each FORMATS as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
      </select>
    </div>
    <label class="option">
      <input type="checkbox" checked={c.auto_convert} onchange={(e) => change({ ...c, auto_convert: e.currentTarget.checked })} />
      <span>
        <b>Convert new songs automatically when they are added</b>
        <span class="desc">Off by default. Songs that can't be converted without losing quality are added as they are; your originals are never deleted.</span>
      </span>
    </label>
  {/if}
</section>
