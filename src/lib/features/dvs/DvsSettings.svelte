<script lang="ts">
  // Settings → DVS: switch it on, choose the input, set each deck up and see
  // what arrives.
  import { onMount } from "svelte";
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { track } from "$lib/status.svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import {
    dvsConfig,
    dvsDevices,
    dvsFormats,
    dvsSaveTimecode,
    dvsSetConfig,
    dvsStatus,
    type DvsConfig,
    type DvsDeckConfig,
    type DvsStatus,
    type InputDevice,
    type TimecodeFormat,
  } from "./api";
  import DvsSignal from "./DvsSignal.svelte";

  // DVS keeps its own settings, so the app's aren't used here.
  let _: SettingsPageProps = $props();

  let config = $state<DvsConfig | null>(null);
  let status = $state<DvsStatus | null>(null);
  let devices = $state<InputDevice[]>([]);
  let formats = $state<TimecodeFormat[]>([]);
  let error = $state("");

  async function listDevices() {
    try {
      devices = await dvsDevices();
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void listDevices();
    dvsFormats().then((f) => (formats = f)).catch((e) => (error = String(e)));
    dvsConfig().then((c) => (config = c)).catch((e) => (error = String(e)));
    // The meters are live only while this page is open.
    const timer = setInterval(async () => {
      if (!config?.enabled || document.hidden) return;
      try {
        status = await dvsStatus(true);
      } catch {
        // The next one will tell.
      }
    }, 60);
    return () => clearInterval(timer);
  });

  async function change(next: Partial<DvsConfig>) {
    if (!config) return;
    config = { ...config, ...next };
    error = "";
    if (!config.enabled) status = null;
    try {
      await dvsSetConfig($state.snapshot(config));
    } catch (e) {
      error = String(e);
    }
  }
  const changeDeck = (deck: number, next: Partial<DvsDeckConfig>) =>
    change({ decks: (config?.decks ?? []).map((d, i) => (i === deck ? { ...d, ...next } : d)) });

  const device = $derived(devices.find((d) => d.id === config?.device));
  const missing = $derived(Boolean(config?.device) && devices.length > 0 && !device);
  const pairs = $derived(Math.max(1, Math.floor((device?.channels ?? 2) / 2)));
  const pairList = (chosen: number) => Array.from({ length: Math.max(pairs, chosen + 1) }, (_, i) => i);
  const pairName = (i: number) => `${2 * i + 1} / ${2 * i + 2}`;

  // The timecode WAV.
  let wavFormat = $state("serato_2a");
  let wavMinutes = $state(10);
  let saving = $state(false);
  let savedTo = $state("");

  async function saveWav() {
    error = "";
    savedTo = "";
    const path = await saveDialog({ defaultPath: `timecode_${wavFormat}.wav`, filters: [{ name: "WAV", extensions: ["wav"] }] });
    if (!path) return;
    saving = true;
    try {
      const minutes = Math.min(60, Math.max(1, Math.round(wavMinutes) || 10));
      await track("Saving timecode…", dvsSaveTimecode(wavFormat, path, minutes));
      savedTo = path;
    } catch (e) {
      error = String(e);
    }
    saving = false;
  }
</script>

{#if error}<p class="banner error">{error}</p>{/if}

<h3>Timecode control (DVS)</h3>
<section>
  <label class="option">
    <input type="checkbox" checked={config?.enabled ?? false} disabled={!config} onchange={(e) => change({ enabled: e.currentTarget.checked })} />
    <span>
      <b>Use timecode vinyl or CDs</b>
      <span class="desc">A turntable or media player plays a timecode signal into an audio input, and the deck follows it: speed, direction and position. The input is only opened while this is on.</span>
    </span>
  </label>
</section>

{#if config?.enabled}
  <h3>Input</h3>
  <section>
    <div class="caps">
      <label>
        <span>Device</span>
        <select value={config.device} onchange={(e) => change({ device: e.currentTarget.value })}>
          <option value="">Choose…</option>
          {#each devices as d (d.id)}<option value={d.id}>{d.name} ({d.channels} ch)</option>{/each}
          {#if missing}<option value={config.device}>Not connected</option>{/if}
        </select>
      </label>
      <label>
        <span>Buffer</span>
        <select value={config.buffer} onchange={(e) => change({ buffer: +e.currentTarget.value })}>
          <option value={0}>Device's own</option>
          {#each [64, 128, 256, 512, 1024] as b (b)}<option value={b}>{b} frames</option>{/each}
        </select>
      </label>
      <label>
        <span>Needle drop (relative)</span>
        <select value={config.needle_drop} onchange={(e) => change({ needle_drop: e.currentTarget.value as DvsConfig["needle_drop"] })}>
          <option value="none">Does nothing</option>
          <option value="cue">Goes to the cue point</option>
          <option value="hot">Goes to the nearest hot cue</option>
        </select>
      </label>
      <button class="secondary compact" onclick={listDevices}>Refresh list</button>
    </div>
    {#if status?.permission_denied}
      <p class="banner error">macOS doesn't let OpenCrate use the microphone, so the input is silent. Allow it in System Settings → Privacy & Security → Microphone, then restart OpenCrate.</p>
    {/if}
    {#if status?.error}<p class="banner error">{status.error}</p>{/if}
    <p class="desc">
      {#if status?.starting}
        Opening the input…
      {:else if status?.sample_rate}
        Listening: {status.channels} channels at {status.sample_rate / 1000} kHz{status.buffer ? `, ${status.buffer} frames` : ""}{status.dropped ? ` · ${status.dropped} frames lost` : ""}
      {:else}
        Not listening.
      {/if}
    </p>
  </section>

  {#each config.decks as d, i (i)}
    <h3>Deck {String.fromCharCode(65 + i)}</h3>
    <section>
      <label class="option">
        <input type="checkbox" checked={d.enabled} onchange={(e) => changeDeck(i, { enabled: e.currentTarget.checked })} />
        <span><b>Control this deck with timecode</b></span>
      </label>
      {#if d.enabled}
        <div class="caps">
          <label>
            <span>Input channels</span>
            <select value={d.pair} onchange={(e) => changeDeck(i, { pair: +e.currentTarget.value })}>
              {#each pairList(d.pair) as p (p)}<option value={p}>{pairName(p)}</option>{/each}
            </select>
          </label>
          <label>
            <span>Timecode</span>
            <select value={d.format} onchange={(e) => changeDeck(i, { format: e.currentTarget.value })}>
              {#each formats as f (f.name)}<option value={f.name}>{f.description}</option>{/each}
            </select>
          </label>
          <label>
            <span>Speed</span>
            <select value={d.rpm45 ? "45" : "33"} onchange={(e) => changeDeck(i, { rpm45: e.currentTarget.value === "45" })}>
              <option value="33">33⅓ rpm</option>
              <option value="45">45 rpm</option>
            </select>
          </label>
          <label>
            <span>Level</span>
            <select value={d.phono ? "phono" : "line"} onchange={(e) => changeDeck(i, { phono: e.currentTarget.value === "phono" })}>
              <option value="line">Line</option>
              <option value="phono">Phono</option>
            </select>
          </label>
          <label>
            <span>Gain</span>
            <input type="range" min="1" max="32" step="0.5" value={d.gain} onchange={(e) => changeDeck(i, { gain: +e.currentTarget.value })} />
            <span class="number">{d.gain}×</span>
          </label>
          <label>
            <span>Mode</span>
            <select value={d.mode} onchange={(e) => changeDeck(i, { mode: e.currentTarget.value as DvsDeckConfig["mode"] })}>
              <option value="absolute">Absolute</option>
              <option value="relative">Relative</option>
              <option value="internal">Internal</option>
            </select>
          </label>
          <label>
            <span>Lead-in (s)</span>
            <input type="number" min="0" max="60" step="1" value={d.lead_in_s} onchange={(e) => changeDeck(i, { lead_in_s: +e.currentTarget.value })} />
          </label>
          <label>
            <input type="checkbox" checked={d.swap} onchange={(e) => changeDeck(i, { swap: e.currentTarget.checked })} />
            <span>Swap left and right</span>
          </label>
        </div>
        <DvsSignal info={status?.decks[i]} />
      {/if}
    </section>
  {/each}
{/if}

<h3>Timecode WAV</h3>
<section>
  <p class="desc first">No control CD? Save the signal as a WAV file, copy it to a USB stick and play it on a media player, with key lock, sync and quantize off and the pitch at 0 %. Use a lead-in of 0.</p>
  <div class="caps">
    <label>
      <span>Timecode</span>
      <select bind:value={wavFormat}>
        {#each formats.filter((f) => f.can_save) as f (f.name)}<option value={f.name}>{f.description}</option>{/each}
      </select>
    </label>
    <label>
      <span>Minutes</span>
      <input type="number" min="1" max="60" bind:value={wavMinutes} />
    </label>
  </div>
  <button class="secondary" onclick={saveWav} disabled={saving}>Save timecode WAV…</button>
  {#if savedTo}<p class="desc">Saved to {savedTo}</p>{/if}
</section>

<style>
  .caps {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 20px;
    margin: 8px 0 10px;
  }
  .caps label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .caps select,
  .caps input[type="number"] {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 4px 6px;
    font: inherit;
  }
  .caps input[type="number"] {
    width: 64px;
  }
  .number {
    width: 36px;
    font-variant-numeric: tabular-nums;
  }
</style>
