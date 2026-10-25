<script lang="ts">
  // Players: the settings a DJ player (CDJ, XDJ, SC6000...) reads from a USB
  // stick. Pick a stick, change settings, save: the old files are backed up
  // first. Rekordbox's My Settings for now; Engine DJ's profile is next.
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { devices, type Device } from "$lib/api";
  import { flash, track } from "$lib/status.svelte";
  import type { TabProps } from "$lib/features/types";
  import { prefsRekordboxRead, prefsRekordboxReplace, prefsRekordboxWrite, type RekordboxView, type SettingView } from "./api";

  let {}: TabProps = $props();

  let sticks = $state<Device[]>([]);
  let stickRoot = $state("");
  let view = $state<RekordboxView | null>(null);
  let error = $state("");
  let busy = $state(false);
  /** Unsaved choices, by "file/key". */
  let pending = $state<Record<string, number>>({});
  let copyFrom = $state("");

  const stick = $derived(sticks.find((s) => s.root === stickRoot) ?? null);
  const others = $derived(sticks.filter((s) => s.root !== stickRoot));
  const id = (s: SettingView) => `${s.file}/${s.key}`;
  const shown = (s: SettingView) => pending[id(s)] ?? s.value;
  const changed = $derived(Object.keys(pending).length);

  /** Settings grouped by where Rekordbox shows them, in file order. */
  const groups = $derived.by(() => {
    const out: { name: string; settings: SettingView[] }[] = [];
    for (const s of view?.settings ?? []) {
      let g = out.find((x) => x.name === s.group);
      if (!g) out.push((g = { name: s.group, settings: [] }));
      g.settings.push(s);
    }
    return out;
  });

  async function listSticks() {
    try {
      sticks = await devices();
      if (!sticks.some((s) => s.root === stickRoot)) stickRoot = sticks[0]?.root ?? "";
    } catch (e) {
      error = String(e);
    }
  }
  onMount(() => {
    void listSticks();
    window.addEventListener("focus", listSticks);
    return () => window.removeEventListener("focus", listSticks);
  });

  async function load() {
    view = null;
    pending = {};
    error = "";
    if (!stickRoot) return;
    try {
      view = await prefsRekordboxRead(stickRoot);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void stickRoot;
    void load();
  });

  function choose(s: SettingView, value: number) {
    const next = { ...pending };
    if (value === s.value) delete next[id(s)];
    else next[id(s)] = value;
    pending = next;
  }

  async function run(label: string, work: () => Promise<void>) {
    busy = true;
    error = "";
    try {
      await track(label, work());
      await load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const save = () =>
    run("Saving player settings…", async () => {
      const changes = Object.entries(pending).map(([k, value]) => {
        const [file, key] = k.split("/");
        return { file, key, value };
      });
      await prefsRekordboxWrite(stickRoot, changes);
      flash(`Saved ${changes.length} setting${changes.length === 1 ? "" : "s"} to ${stick?.name}. The old files are backed up.`, 6000);
    });

  async function reset() {
    const ok = await ask(`Replace all of ${stick?.name}'s Rekordbox player settings with Rekordbox's defaults? The current files are backed up first.`, {
      title: "Reset player settings?",
      kind: "warning",
      okLabel: "Reset",
    });
    if (ok) await run("Resetting player settings…", () => prefsRekordboxReplace(stickRoot, { from: "Defaults" }));
  }

  async function copy() {
    const from = others.find((s) => s.root === copyFrom);
    if (!from) return;
    const ok = await ask(`Replace ${stick?.name}'s Rekordbox player settings with the ones on ${from.name}? The current files are backed up first.`, {
      title: "Copy player settings?",
      okLabel: "Copy",
    });
    if (ok) await run("Copying player settings…", () => prefsRekordboxReplace(stickRoot, { from: "Stick", stick: from.root }));
  }

  const FILE_NAMES: Record<string, string> = {
    "MYSETTING.DAT": "player",
    "MYSETTING2.DAT": "player (jog, pads, waveform)",
    "DJMMYSETTING.DAT": "mixer",
    "DEVSETTING.DAT": "device",
  };
</script>

<div class="players">
  <header>
    <div class="pick">
      <label for="stick">USB stick</label>
      {#if sticks.length}
        <select id="stick" bind:value={stickRoot} disabled={busy}>
          {#each sticks as s (s.root)}<option value={s.root}>{s.name}</option>{/each}
        </select>
      {:else}
        <span class="muted">No stick plugged in.</span>
      {/if}
    </div>
    <p class="muted intro">
      The settings your CDJ, XDJ or other Pioneer DJ player takes from the stick (Rekordbox → Preferences → DJ System → My Settings). Engine DJ players' profiles come next.
    </p>
  </header>

  {#if error}<p class="banner error">{error}</p>{/if}

  {#if view}
    {#if view.missing.length}
      <p class="banner">
        This stick has no {view.missing.map((m) => FILE_NAMES[m] ?? m).join(", ")} settings file{view.missing.length === 1 ? "" : "s"} yet ({view.missing.join(", ")}).
        <button onclick={() => run("Creating settings files…", () => prefsRekordboxReplace(stickRoot, { from: "Defaults" }).then(() => undefined))} disabled={busy}>Create with Rekordbox's defaults</button>
      </p>
    {/if}

    <div class="bar">
      <button class="primary" onclick={save} disabled={busy || !changed}>Save{changed ? ` ${changed} change${changed === 1 ? "" : "s"}` : ""} to the stick</button>
      <button onclick={() => (pending = {})} disabled={busy || !changed}>Discard</button>
      <span class="grow"></span>
      {#if others.length}
        <select bind:value={copyFrom} disabled={busy} aria-label="Copy settings from">
          <option value="">Copy settings from…</option>
          {#each others as s (s.root)}<option value={s.root}>{s.name}</option>{/each}
        </select>
        <button onclick={copy} disabled={busy || !copyFrom}>Copy</button>
      {/if}
      <button onclick={reset} disabled={busy}>Reset to defaults…</button>
    </div>

    <div class="list">
      {#each groups as g (g.name)}
        <h3>{g.name}</h3>
        {#each g.settings as s (id(s))}
          <div class="row" class:edited={id(s) in pending}>
            <span class="name">{s.label}</span>
            <span class="choices">
              {#each s.choices as c (c.value)}
                <button class:on={shown(s) === c.value} onclick={() => choose(s, c.value)} disabled={busy}>{c.label}</button>
              {/each}
              {#if !s.choices.some((c) => c.value === shown(s))}
                <span class="tag" title="A value this version of OpenCrate doesn't know; it stays as it is until you pick another.">unknown (0x{s.value.toString(16).toUpperCase()})</span>
              {/if}
            </span>
          </div>
        {/each}
      {/each}
    </div>
  {:else if stickRoot && !error}
    <p class="muted pad">Reading the stick's settings…</p>
  {/if}
</div>

<style>
  .players {
    height: 100%;
    overflow-y: auto;
    padding: 16px 24px 32px;
    max-width: 980px;
  }
  header {
    margin-bottom: 12px;
  }
  .pick {
    display: flex;
    gap: 10px;
    align-items: center;
  }
  .intro {
    margin: 8px 0 0;
    font-size: 13px;
  }
  .bar {
    display: flex;
    gap: 8px;
    align-items: center;
    margin: 12px 0 8px;
    position: sticky;
    top: 0;
    padding: 8px 0;
    background: var(--bg);
    z-index: 1;
  }
  .grow {
    flex: 1;
  }
  h3 {
    margin: 18px 0 6px;
    font-size: 12px;
    letter-spacing: 0.06em;
    color: var(--accent);
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 6px 10px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
  }
  .row.edited {
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .name {
    font-size: 13px;
  }
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    justify-content: flex-end;
  }
  .choices button {
    font-size: 12px;
    padding: 3px 10px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    border-radius: 3px;
    cursor: pointer;
  }
  .choices button:hover:not(.on) {
    background: var(--hover);
  }
  .choices button.on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-text);
    font-weight: 600;
  }
  .tag {
    font-size: 11px;
    color: var(--muted);
    align-self: center;
  }
  .pad {
    padding: 8px 0;
  }
</style>
