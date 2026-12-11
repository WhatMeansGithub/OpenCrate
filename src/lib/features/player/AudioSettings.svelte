<script lang="ts">
  // Settings → Audio: the output device. Devices are listed when the page
  // opens (they come and go).
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { audioOutputOptions, audioOutputs, audioStatus, type OutputDevice, type OutputOptions } from "./api";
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

  // What the chosen device can do; refreshed when the device changes.
  let options = $state<OutputOptions | null>(null);
  let notice = $state<string | null>(null);
  async function loadOptions() {
    try {
      options = await audioOutputOptions(settings.audio_output);
    } catch {
      options = null;
    }
  }
  $effect(() => {
    settings.audio_output;
    loadOptions();
  });
  const RATES = [44100, 48000, 88200, 96000];
  const BUFFERS = [128, 256, 512, 1024, 2048];
  const rates = $derived(RATES.filter((r) => options?.sample_rates.includes(r) || r === settings.sample_rate));
  const buffers = $derived(BUFFERS.filter((b) => !options?.buffer || (b >= options.buffer[0] && b <= options.buffer[1]) || b === settings.buffer_size));
  const pairs = $derived(Math.max(1, Math.min(8, Math.floor((options?.channels ?? 2) / 2))));

  async function setMode(change: Partial<typeof settings>) {
    switching = true;
    await save({ ...settings, ...change });
    await reconnectAudio();
    try {
      notice = (await audioStatus())?.notice ?? null;
    } catch {
      notice = null;
    }
    switching = false;
  }

  async function setOutput(id: string) {
    if (id === settings.audio_output) return;
    switching = true;
    // Channel choices belong to the device left behind.
    await save({ ...settings, audio_output: id, output_channels: 0, cue_channels: null, deck_a_channels: 0, deck_b_channels: 1, deck_c_channels: 2, deck_d_channels: 3 });
    await reconnectAudio();
    switching = false;
  }
  const external = $derived(settings.output_mode === "external");
  const pairName = (i: number) => `${2 * i + 1} / ${2 * i + 2}`;
  const deckOutputs = [
    ["A", "deck_a_channels"],
    ["B", "deck_b_channels"],
    ["C", "deck_c_channels"],
    ["D", "deck_d_channels"],
  ] as const;
  /** The pairs to offer, always including the one chosen. */
  const pairList = (chosen: number) => Array.from({ length: Math.max(pairs, chosen + 1) }, (_, i) => i);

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

<h3>Sound format</h3>
<section>
  <p class="desc first">Leave these on the device's own unless your audio interface needs something specific. A smaller buffer means less delay but can crackle on a busy computer.</p>
  <div class="caps">
    <label>
      <span>Sample rate</span>
      <select value={settings.sample_rate} disabled={switching} onchange={(e) => setMode({ sample_rate: +e.currentTarget.value })}>
        <option value={0}>Device's own</option>
        {#each rates as r (r)}<option value={r}>{r / 1000} kHz</option>{/each}
      </select>
    </label>
    <label>
      <span>Buffer size</span>
      <select value={settings.buffer_size} disabled={switching} onchange={(e) => setMode({ buffer_size: +e.currentTarget.value })}>
        <option value={0}>Device's own</option>
        {#each buffers as b (b)}<option value={b}>{b} frames</option>{/each}
      </select>
    </label>
  </div>
</section>

<h3>Mixing</h3>
<section>
  <label class="option">
    <input type="radio" name="output-mode" checked={!external} disabled={switching} onchange={() => setMode({ output_mode: "internal" })} />
    <span>
      <b>Mix in OpenCrate</b>
      <span class="desc">All decks play through one stereo output, with an optional second one for headphones.</span>
    </span>
  </label>
  <label class="option">
    <input type="radio" name="output-mode" checked={external} disabled={switching} onchange={() => setMode({ output_mode: "external" })} />
    <span>
      <b>External mixer</b>
      <span class="desc">Each deck has its own stereo output into a hardware mixer. Your mixer does the volume, crossfader and headphones.</span>
    </span>
  </label>
  <div class="caps">
    {#if external}
      {#each deckOutputs as [name, key] (key)}
        <label>
          <span>Deck {name}</span>
          <select value={settings[key]} disabled={switching} onchange={(e) => setMode({ [key]: +e.currentTarget.value })}>
            {#each pairList(settings[key]) as i (i)}<option value={i}>{pairName(i)}</option>{/each}
          </select>
        </label>
      {/each}
    {:else}
      <label>
        <span>Main output</span>
        <select value={settings.output_channels} disabled={switching} onchange={(e) => setMode({ output_channels: +e.currentTarget.value })}>
          {#each pairList(settings.output_channels) as i (i)}<option value={i}>{pairName(i)}</option>{/each}
        </select>
      </label>
      <label>
        <span>Headphones</span>
        <select
          value={settings.cue_channels ?? -1}
          disabled={switching}
          onchange={(e) => setMode({ cue_channels: +e.currentTarget.value < 0 ? null : +e.currentTarget.value })}
        >
          <option value={-1}>Off</option>
          {#each pairList(settings.cue_channels ?? 0) as i (i)}
            {#if i !== settings.output_channels || i === settings.cue_channels}<option value={i}>{pairName(i)}</option>{/if}
          {/each}
        </select>
      </label>
      <label>
        <span>Crossfader</span>
        <select value={settings.crossfader_curve} onchange={(e) => save({ ...settings, crossfader_curve: e.currentTarget.value })}>
          <option value="smooth">Smooth</option>
          <option value="power">Constant power</option>
          <option value="linear">Linear</option>
          <option value="cut">Sharp cut</option>
        </select>
      </label>
      <label>
        <span>Volume faders</span>
        <select value={settings.fader_curve} onchange={(e) => save({ ...settings, fader_curve: e.currentTarget.value })}>
          <option value="linear">Linear</option>
          <option value="gradual">Gradual</option>
          <option value="fast">Fast</option>
        </select>
      </label>
    {/if}
  </div>
  {#if options && pairs < 2}
    <p class="desc">This device has one stereo output. Headphones and an external mixer need at least two.</p>
  {/if}
  {#if notice}<p class="banner error">{notice}</p>{/if}
</section>

<h3>Limiter</h3>
<section>
  <label class="option">
    <input type="checkbox" checked={settings.limiter} disabled={external} onchange={(e) => save({ ...settings, limiter: e.currentTarget.checked })} />
    <span>
      <b>Limit the output</b>
      <span class="desc">Turns the sound down for a moment when the decks together would be too loud, instead of letting it distort. Quieter sound isn't changed.{external ? " Not used with an external mixer." : ""}</span>
    </span>
  </label>
</section>

<style>
  .caps {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 20px;
    margin: 8px 0 10px;
  }
  .caps label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .caps select {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 4px 6px;
    font: inherit;
  }
</style>
