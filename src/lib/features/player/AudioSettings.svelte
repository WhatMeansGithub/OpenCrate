<script lang="ts">
  // Settings → Audio: the output device. Devices are listed when the page
  // opens (they come and go).
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { audioOutputs, type OutputDevice } from "./api";
  import { reconnectAudio } from "./playback.svelte";

  let { settings, save }: SettingsPageProps = $props();
  let outputs = $state<OutputDevice[] | null>(null);
  let switching = $state(false);
  let error = $state("");

  async function listOutputs() {
    try {
      outputs = await audioOutputs();
    } catch (e) {
      error = String(e);
    }
  }
  onMount(listOutputs);

  async function setOutput(id: string) {
    if (id === settings.audio_output) return;
    switching = true;
    await save({ ...settings, audio_output: id });
    await reconnectAudio();
    switching = false;
  }
  const defaultName = $derived(outputs?.find((o) => o.is_default)?.name);
  const missing = $derived(settings.audio_output && outputs && !outputs.some((o) => o.id === settings.audio_output));
</script>

<h3>Output device</h3>
<section>
  <p class="desc first">Where OpenCrate plays its decks: built-in speakers, headphones, or an audio interface or DJ controller.</p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if outputs === null}
    <p class="muted">Looking for audio devices…</p>
  {:else}
    <label class="option">
      <input type="radio" name="output" checked={settings.audio_output === ""} disabled={switching} onchange={() => setOutput("")} />
      <span>
        <b>System default</b>
        <span class="desc">Follows your computer's sound setting{defaultName ? ` (now: ${defaultName})` : ""}, as it is when OpenCrate starts playing.</span>
      </span>
    </label>
    {#each outputs as o (o.id)}
      <label class="option">
        <input type="radio" name="output" checked={settings.audio_output === o.id} disabled={switching} onchange={() => setOutput(o.id)} />
        <span><b>{o.name}</b>{#if o.is_default}<span class="tag">system default</span>{/if}</span>
      </label>
    {/each}
    {#if missing}
      <p class="banner error">The chosen device isn't connected, so OpenCrate plays on the system default until it's back.</p>
    {/if}
    <div class="row-buttons">
      <button class="reset" onclick={listOutputs} disabled={switching}>Refresh list</button>
      {#if switching}<span class="muted small">Switching… loaded tracks pause and stay where they were.</span>{/if}
    </div>
  {/if}
</section>
