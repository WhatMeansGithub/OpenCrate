<script lang="ts">
  // Players: the settings a DJ player (CDJ, XDJ, SC6000...) reads from a USB
  // stick, and Rekordbox's own copy of them on this computer. Pick where,
  // change settings, save: the old files are backed up first. Rekordbox's
  // My Settings, or Engine DJ's profile (a stick only).
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { devices, type Device } from "$lib/api";
  import { flash, track } from "$lib/status.svelte";
  import type { TabProps } from "$lib/features/types";
  import EnginePanel from "./EnginePanel.svelte";
  import MenusPanel from "./MenusPanel.svelte";
  import {
    prefsGetSync,
    prefsRekordboxRead,
    prefsRekordboxReplace,
    prefsRekordboxWrite,
    prefsSetSync,
    type RekordboxView,
    type SettingView,
    type Target,
  } from "./api";

  let {}: TabProps = $props();

  const COMPUTER = "computer";
  let sticks = $state<Device[]>([]);
  /** A stick's root, or COMPUTER. */
  let where = $state(COMPUTER);
  let view = $state<RekordboxView | null>(null);
  let error = $state("");
  let busy = $state(false);
  /** Unsaved choices, by "file/key". */
  let pending = $state<Record<string, number>>({});
  let copyFrom = $state("");
  let syncOn = $state(true);
  let page = $state("PLAYER");
  /** Which player family's settings are open. */
  let app = $state<"rekordbox" | "engine">("rekordbox");

  const target = $derived<Target>(where === COMPUTER ? { kind: "Computer" } : { kind: "Stick", path: where });
  const stick = $derived(sticks.find((s) => s.root === where) ?? null);
  const placeName = $derived(where === COMPUTER ? "Rekordbox on this computer" : (stick?.name ?? "the stick"));
  const others = $derived(sticks.filter((s) => s.root !== where));
  const id = (s: SettingView) => `${s.file}/${s.key}`;
  const shown = (s: SettingView) => pending[id(s)] ?? s.value;
  const changed = $derived(Object.keys(pending).length);

  /** The sub-tabs: where Rekordbox puts the settings. */
  const PAGES: { id: string; name: string }[] = [
    { id: "PLAYER", name: "Player" },
    { id: "MIXER", name: "Mixer" },
    { id: "GENERAL", name: "General" },
    // On a stick only: its browse menus (not part of My Settings).
    { id: "CATEGORY", name: "Category" },
    { id: "SORT", name: "Sort" },
    { id: "COLUMN", name: "Column" },
    { id: "COLOR", name: "Color" },
  ];
  const MENU_PAGES = ["CATEGORY", "SORT", "COLUMN", "COLOR"];
  const onMenus = $derived(MENU_PAGES.includes(page) && where !== COMPUTER);
  const pageOf = (s: SettingView) => s.group.split(" › ")[0];
  const countOn = (p: string) => (MENU_PAGES.includes(p) ? (where === COMPUTER ? 0 : 1) : (view?.settings ?? []).filter((s) => pageOf(s) === p).length);

  /** The open sub-tab's settings, grouped as Rekordbox shows them. */
  const groups = $derived.by(() => {
    const out: { name: string; settings: SettingView[] }[] = [];
    for (const s of view?.settings ?? []) {
      if (pageOf(s) !== page) continue;
      const name = s.group.includes(" › ") ? s.group.split(" › ").slice(1).join(" › ") : "";
      let g = out.find((x) => x.name === name);
      if (!g) out.push((g = { name, settings: [] }));
      g.settings.push(s);
    }
    return out;
  });

  async function listSticks() {
    try {
      sticks = await devices();
      if (where !== COMPUTER && !sticks.some((s) => s.root === where)) where = sticks[0]?.root ?? COMPUTER;
    } catch (e) {
      error = String(e);
    }
  }
  onMount(() => {
    void listSticks();
    void prefsGetSync().then((v) => (syncOn = v));
    window.addEventListener("focus", listSticks);
    return () => window.removeEventListener("focus", listSticks);
  });

  async function load() {
    view = null;
    pending = {};
    error = "";
    copyFrom = "";
    try {
      view = await prefsRekordboxRead(target);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void where;
    if (app === "engine") {
      view = null;
      error = "";
      return;
    }
    if (where === COMPUTER && MENU_PAGES.includes(page)) page = "PLAYER";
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

  /** After a stick's settings changed: also put them into Rekordbox's own, when asked to. */
  async function followOnComputer() {
    if (where === COMPUTER || !syncOn) return;
    try {
      await prefsRekordboxReplace({ kind: "Computer" }, { from: "Stick", path: where });
    } catch (e) {
      flash(`The stick is saved, but Rekordbox's own My Settings weren't changed: ${e}`, 12000);
    }
  }

  const save = () =>
    run("Saving player settings…", async () => {
      const changes = Object.entries(pending).map(([k, value]) => {
        const [file, key] = k.split("/");
        return { file, key, value };
      });
      await prefsRekordboxWrite(target, changes);
      await followOnComputer();
      flash(`Saved ${changes.length} setting${changes.length === 1 ? "" : "s"} to ${placeName}. The old files are backed up.`, 6000);
    });

  async function reset() {
    const ok = await ask(`Replace all of ${placeName}'s Rekordbox player settings with Rekordbox's defaults? The current files are backed up first.`, {
      title: "Reset player settings?",
      kind: "warning",
      okLabel: "Reset",
    });
    if (!ok) return;
    await run("Resetting player settings…", async () => {
      await prefsRekordboxReplace(target, { from: "Defaults" });
      await followOnComputer();
    });
  }

  async function copyFromStick() {
    const from = others.find((s) => s.root === copyFrom);
    if (!from) return;
    const ok = await ask(`Replace ${placeName}'s Rekordbox player settings with the ones on ${from.name}? The current files are backed up first.`, {
      title: "Copy player settings?",
      okLabel: "Copy",
    });
    if (!ok) return;
    await run("Copying player settings…", async () => {
      await prefsRekordboxReplace(target, { from: "Stick", path: from.root });
      await followOnComputer();
    });
  }

  async function takeComputers() {
    const ok = await ask(`Replace ${placeName}'s Rekordbox player settings with Rekordbox's own on this computer? The current files are backed up first.`, {
      title: "Use Rekordbox's settings?",
      okLabel: "Replace",
    });
    if (ok) await run("Copying Rekordbox's settings…", () => prefsRekordboxReplace(target, { from: "Computer" }));
  }

  async function toggleSync(on: boolean) {
    syncOn = on;
    try {
      await prefsSetSync(on);
    } catch (e) {
      error = String(e);
    }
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
    <div class="devices" role="tablist" aria-label="Where the settings are">
      <button role="tab" aria-selected={where === COMPUTER} class:on={where === COMPUTER} onclick={() => (where = COMPUTER)} disabled={busy}>
        <svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="5" width="16" height="11" rx="1.5" /><path d="M2 19h20" /></svg>
        This computer
      </button>
      {#each sticks as s (s.root)}
        <button role="tab" aria-selected={where === s.root} class:on={where === s.root} onclick={() => (where = s.root)} disabled={busy} title={s.root}>
          <svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="2" width="8" height="9" rx="1" /><path d="M10.5 5h.01M13.5 5h.01" /><path d="M7 11h10v3a5 5 0 0 1-10 0z" /><path d="M12 19v3" /></svg>
          {s.name}
        </button>
      {/each}
    </div>
    <div class="pick">
      <div class="subnav" role="tablist" aria-label="Player family">
        <button role="tab" aria-selected={app === "rekordbox"} class:on={app === "rekordbox"} onclick={() => (app = "rekordbox")}>Rekordbox</button>
        <button role="tab" aria-selected={app === "engine"} class:on={app === "engine"} onclick={() => (app = "engine")}>Engine DJ</button>
      </div>
      {#if where !== COMPUTER && app === "rekordbox"}
        <label class="sync" title="When you save a stick's settings, Rekordbox's own My Settings on this computer get the same values, so Rekordbox doesn't ask to update the device. Needs Rekordbox closed.">
          <input type="checkbox" checked={syncOn} onchange={(e) => toggleSync(e.currentTarget.checked)} />
          Keep Rekordbox's own settings the same
        </label>
      {/if}
    </div>
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if view?.missing.length}
      <p class="banner">
        {placeName} has no {view.missing.map((m) => FILE_NAMES[m] ?? m).join(", ")} settings file{view.missing.length === 1 ? "" : "s"} yet ({view.missing.join(", ")}).
        <button class="secondary" onclick={() => run("Creating settings files…", () => prefsRekordboxReplace(target, { from: "Defaults" }))} disabled={busy}>Create with Rekordbox's defaults</button>
      </p>
    {/if}
    {#if view?.differs_from_computer?.length}
      <p class="banner">
        {view.differs_from_computer.length} setting{view.differs_from_computer.length === 1 ? "" : "s"} differ from Rekordbox's own on this computer ({view.differs_from_computer.slice(0, 3).join(", ")}{view.differs_from_computer.length > 3 ? "…" : ""}).
        Rekordbox will ask whether to update the device.
        <button class="secondary" onclick={takeComputers} disabled={busy}>Use Rekordbox's settings</button>
      </p>
    {/if}
    {#if view}
      <div class="bar">
        <div class="subnav" role="tablist" aria-label="Settings pages">
          {#each PAGES as p (p.id)}
            {#if countOn(p.id)}
              <button role="tab" aria-selected={page === p.id} class:on={page === p.id} onclick={() => (page = p.id)}>{p.name}</button>
            {/if}
          {/each}
        </div>
        <span class="grow"></span>
        {#if !onMenus}
        <button class="primary" onclick={save} disabled={busy || !changed}>Save{changed ? ` ${changed} change${changed === 1 ? "" : "s"}` : ""}</button>
        <button class="secondary" onclick={() => (pending = {})} disabled={busy || !changed}>Discard</button>
        {#if others.length}
          <select bind:value={copyFrom} disabled={busy} aria-label="Copy settings from">
            <option value="">Copy from…</option>
            {#each others as s (s.root)}<option value={s.root}>{s.name}</option>{/each}
          </select>
          <button class="secondary" onclick={copyFromStick} disabled={busy || !copyFrom}>Copy</button>
        {/if}
        <button class="secondary" onclick={reset} disabled={busy}>Reset…</button>
        {/if}
      </div>
    {/if}
  </header>

  <div class="scroll">
    {#if app === "engine"}
      {#key where}
        <EnginePanel stick={where === COMPUTER ? null : where} stickName={where === COMPUTER ? "" : placeName} sticks={sticks.map((s) => ({ root: s.root, name: s.name }))} />
      {/key}
    {:else if onMenus}
      <MenusPanel stick={where} stickName={placeName} {page} />
    {:else if view}
      {#each groups as g (g.name)}
        {#if g.name}<h3>{g.name}</h3>{/if}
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
    {:else if !error}
      <p class="muted pad">Reading the settings…</p>
    {/if}
  </div>
</div>

<style>
  .players {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  header {
    padding: 12px 24px 0;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .devices {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    padding-bottom: 10px;
  }
  .devices button {
    padding: 6px 14px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    border-radius: 4px;
    cursor: pointer;
    font-size: 13px;
  }
  .devices button:hover:not(.on) {
    background: var(--hover);
  }
  .devices button.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
    font-weight: 600;
  }
  .ico {
    width: 15px;
    height: 15px;
    vertical-align: -2px;
    margin-right: 4px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .pick {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
  }
  .sync {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 13px;
    margin-left: 12px;
  }
  .bar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 10px 0;
  }
  .grow {
    flex: 1;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 4px 24px 32px;
    max-width: 980px;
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
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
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
