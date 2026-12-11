<script lang="ts">
  // Settings → Controllers: switch DJ controller support on, choose each
  // device's mapping, and assign controls by pressing them (MIDI learn).
  import { onMount } from "svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { ask } from "$lib/dialog.svelte";
  import { flash } from "$lib/status.svelte";
  import {
    controllersDeleteMapping,
    controllersFunctions,
    controllersMappings,
    controllersRescan,
    controllersSetChoice,
    controllersSetEnabled,
    controllersStatus,
    learnPoll,
    learnStart,
    learnStop,
    type ControllerDevice,
    type ControllerFunction,
    type ControllersStatus,
    type MappingOption,
  } from "./api";

  let {}: SettingsPageProps = $props();
  let status = $state<ControllersStatus | null>(null);
  let mappings = $state<MappingOption[]>([]);
  let functions = $state<ControllerFunction[]>([]);
  let error = $state("");
  let busy = $state(false);

  // MIDI learn.
  let learnPort = $state("");
  let learnControl = $state("");
  let listening = $state(false);
  let learnTimer: ReturnType<typeof setTimeout> | undefined;

  const midi = $derived(status?.devices.filter((d) => !d.hid) ?? []);
  const own = $derived(mappings.filter((m) => m.own));
  const bundled = $derived(mappings.filter((m) => !m.own));
  /** The functions under their group ("Deck A", "Mixer", ...). */
  const groups = $derived.by(() => {
    const out = new Map<string, ControllerFunction[]>();
    for (const f of functions) {
      const list = out.get(f.group);
      if (list) list.push(f);
      else out.set(f.group, [f]);
    }
    return [...out];
  });
  const port = $derived(midi.some((d) => d.port === learnPort) ? learnPort : (midi[0]?.port ?? ""));

  async function load() {
    try {
      status = await controllersStatus();
    } catch (e) {
      error = String(e);
    }
  }

  async function loadMappings() {
    try {
      mappings = await controllersMappings();
      functions = await controllersFunctions();
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    // Devices are plugged in and out while the page is open.
    const timer = setInterval(load, 1500);
    return () => {
      clearInterval(timer);
      if (listening) void stopLearning();
    };
  });

  // The list of mappings is only read once it's needed (and not on every
  // status poll: hence the derived flag).
  const enabled = $derived(status?.enabled ?? false);
  $effect(() => {
    if (enabled) void loadMappings();
  });

  async function run(work: () => Promise<unknown>) {
    error = "";
    try {
      await work();
    } catch (e) {
      error = String(e);
    }
    await load();
  }

  async function toggle(on: boolean) {
    busy = true;
    await run(async () => {
      if (!on) await stopLearning();
      await controllersSetEnabled(on);
    });
    busy = false;
  }

  async function startLearning() {
    error = "";
    try {
      await learnStart(port, learnControl);
      listening = true;
      learnTimer = setTimeout(poll, 150);
    } catch (e) {
      error = String(e);
    }
  }

  async function poll() {
    if (!listening) return;
    try {
      const learned = await learnPoll();
      if (!listening) return;
      if (learned) {
        listening = false;
        flash(learned.before.length ? `Assigned. That control did "${learned.before.join(", ")}" before.` : "Assigned.", 6000);
        await loadMappings();
        await load();
        return;
      }
      learnTimer = setTimeout(poll, 150);
    } catch (e) {
      listening = false;
      error = String(e);
    }
  }

  async function stopLearning() {
    listening = false;
    clearTimeout(learnTimer);
    await learnStop().catch((e) => (error = String(e)));
  }

  async function remove(m: MappingOption) {
    const ok = await ask(`Delete your mapping "${m.name}"? Its device goes back to the automatic mapping.`, {
      title: "Delete mapping?",
      kind: "warning",
      okLabel: "Delete",
    });
    if (!ok) return;
    await run(() => controllersDeleteMapping(m.value));
    await loadMappings();
  }

  function stateText(d: ControllerDevice) {
    if (d.problem) return d.problem;
    if (d.running) return `Running: ${d.running}`;
    if (d.choice === "off") return "Switched off";
    if (!d.auto && d.choice === "auto") return "No mapping: choose one, or assign its controls below";
    return "Starting…";
  }
</script>

<h3>Controllers</h3>
<section>
  <p class="desc first">
    Play the decks from DJ hardware: controllers and players that send MIDI, and some USB HID controllers, using the mappings of the
    Mixxx project and OpenCrate's own. Off until you switch it on. A controller never replaces the track of a deck that's playing.
  </p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if status}
    <label class="option">
      <input type="checkbox" checked={status.enabled} disabled={busy} onchange={(e) => toggle(e.currentTarget.checked)} />
      <span>
        <b>Use DJ controllers</b>
        <span class="desc">Connected devices are picked up by themselves, also after plugging in.</span>
      </span>
    </label>
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</section>

{#if status?.enabled}
  <section>
    <h4>Connected devices</h4>
    {#each status.devices as d (d.port)}
      <div class="device">
        <span>
          <b>{d.port}</b>
          <span class="desc">{stateText(d)}</span>
        </span>
        <select value={d.choice} aria-label="Mapping for {d.port}" onchange={(e) => run(() => controllersSetChoice(d.port, e.currentTarget.value))}>
          <option value="auto">Automatic{d.auto ? ` (${d.auto})` : " (none found)"}</option>
          <option value="off">Off</option>
          {#if !d.hid}
            {#if own.length}
              <optgroup label="Your own">
                {#each own as m (m.value)}<option value={m.value}>{m.name}</option>{/each}
              </optgroup>
            {/if}
            <optgroup label="Included">
              {#each bundled as m (m.value)}<option value={m.value}>{m.name}</option>{/each}
            </optgroup>
          {/if}
        </select>
      </div>
    {:else}
      <p class="muted">No controller connected.</p>
    {/each}
    <div class="row-buttons">
      <button class="secondary compact" onclick={() => run(controllersRescan)}>Look again</button>
    </div>
  </section>

  <section>
    <h4>Assign a control (MIDI learn)</h4>
    <p class="desc first">
      Choose the device and what the control should do, press Learn, then press or turn it on the hardware. It's saved as your own
      mapping; the device keeps everything else its mapping does.
    </p>
    {#if midi.length}
      <div class="row-buttons">
        <select value={port} disabled={listening} aria-label="Device" onchange={(e) => (learnPort = e.currentTarget.value)}>
          {#each midi as d (d.port)}<option value={d.port}>{d.port}</option>{/each}
        </select>
        <select bind:value={learnControl} disabled={listening} aria-label="Function">
          <option value="" disabled>Choose what it does…</option>
          {#each groups as [group, list] (group)}
            <optgroup label={group}>
              {#each list as f (f.control)}<option value={f.control}>{f.label}</option>{/each}
            </optgroup>
          {/each}
        </select>
        <button class="primary" disabled={listening || !learnControl} onclick={startLearning}>Learn</button>
        {#if listening}
          <span class="muted">Move the control now…</span>
          <button class="secondary compact" onclick={stopLearning}>Cancel</button>
        {/if}
      </div>
    {:else}
      <p class="muted">Connect a MIDI device first.</p>
    {/if}
    {#if own.length}
      <h4>Your own mappings</h4>
      {#each own as m (m.value)}
        <div class="device">
          <span>{m.name}</span>
          <button class="danger compact" onclick={() => remove(m)}>Delete</button>
        </div>
      {/each}
    {/if}
  </section>
{/if}

<style>
  .device {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 6px 0;
  }
  .device select,
  .row-buttons select {
    max-width: 320px;
  }
  .row-buttons {
    flex-wrap: wrap;
  }
</style>
