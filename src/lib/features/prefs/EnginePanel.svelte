<script lang="ts">
  // Engine DJ profiles. With a stick: its profile (Engine Library/user.profile,
  // what the player reads), editable here; picking one of Engine DJ's named
  // profiles puts it straight on the stick (the old file is backed up).
  // Without a stick (this computer): edit Engine DJ's named profiles.
  // The parent re-creates this panel when the stick changes.
    import { flash, track } from "$lib/status.svelte";
  import { ui } from "$lib/ui.svelte";
  import {
    prefsEngineProfiles,
    prefsEngineRead,
    prefsEngineSaveAs,
    prefsEngineUse,
    prefsEngineWrite,
    type EngineSetting,
    type EngineTarget,
    type EngineView,
  } from "./api";

  let { stick, stickName, sticks = [] }: { stick: string | null; stickName: string; sticks?: { root: string; name: string }[] } = $props();

  type Value = EngineSetting["value"];
  let profiles = $state<string[]>([]);
  /** On this computer: what is being edited, "p:<profile name>" or "s:<stick root>". */
  let editing = $state("");
  const onStick = $derived(stick !== null);
  const entries = $derived([
    ...sticks.map((s) => ({ id: `s:${s.root}`, label: `${s.name} (USB stick)` })),
    ...profiles.map((p) => ({ id: `p:${p}`, label: p })),
  ]);
  const target = $derived<EngineTarget | null>(
    stick !== null
      ? { kind: "Stick", path: stick }
      : editing.startsWith("s:")
        ? { kind: "Stick", path: editing.slice(2) }
        : editing.startsWith("p:")
          ? { kind: "Profile", name: editing.slice(2) }
          : null,
  );
  const placeName = $derived(
    stick !== null ? stickName : editing.startsWith("s:") ? (sticks.find((s) => `s:${s.root}` === editing)?.name ?? "the stick") : `the profile "${editing.slice(2)}"`,
  );
  let view = $state<EngineView | null>(null);
  let error = $state("");
  let busy = $state(false);
  let pending = $state<Record<string, Value>>({});
  let newName = $state("");

  const changed = $derived(Object.keys(pending).length);
  const shown = (s: EngineSetting) => (s.key in pending ? pending[s.key] : s.value);
  const GROUPS = ["Playback", "Cues/Loops", "Display", "Safety", "Library", "Deck colors", "Other"];
  const DECK_COLORS = "Deck colors";
  /** The settings by page, in the order of Engine DJ's window. The deck colours get their own grid. */
  const pages = $derived(
    GROUPS.map((name) => ({ name, settings: (view?.settings ?? []).filter((s) => s.group === name && (name !== DECK_COLORS || s.key === "Product")) })).filter(
      (g) => g.settings.length,
    ),
  );

  const byKey = (key: string) => view?.settings.find((s) => s.key === key);
  const device = $derived(String(shownKey("Product") ?? "Players"));
  function shownKey(key: string) {
    const s = byKey(key);
    return s ? shown(s) : undefined;
  }
  /** Engine's deck colour grid: the Players have two layers per player, the consoles one colour per deck. */
  const deckGrid = $derived.by(() => {
    if (device === "Players") {
      return {
        columns: ["PLAYER 1", "PLAYER 2", "PLAYER 3", "PLAYER 4"],
        rows: [
          { name: "Layer A", keys: ["PlayerColor1A", "PlayerColor2A", "PlayerColor3A", "PlayerColor4A"] },
          { name: "Layer B", keys: ["PlayerColor1B", "PlayerColor2B", "PlayerColor3B", "PlayerColor4B"] },
        ],
      };
    }
    const n = device === "2 Deck Consoles" ? 2 : 4;
    return {
      columns: Array.from({ length: n }, (_, i) => `DECK ${i + 1}`),
      rows: [{ name: "Color", keys: Array.from({ length: n }, (_, i) => `PlayerColor${i + 1}`) }],
    };
  });
  const colorOf = (key: string) => String(shownKey(key) ?? "#ff808080");

  // The colour wheel: eight segments clockwise from the top, as in Engine DJ.
  const NAMES = ["Purple", "Red", "Orange", "Yellow", "Lime", "Green", "Cyan", "Blue"];
  let wheelFor = $state<string | null>(null);
  let hover = $state(-1);
  function segment(i: number) {
    const [r0, r1] = [50, 100];
    const a0 = (i * 45 * Math.PI) / 180;
    const a1 = ((i + 1) * 45 * Math.PI) / 180;
    const pt = (r: number, a: number) => `${(r * Math.sin(a)).toFixed(2)} ${(-r * Math.cos(a)).toFixed(2)}`;
    return `M ${pt(r0, a0)} L ${pt(r1, a0)} A ${r1} ${r1} 0 0 1 ${pt(r1, a1)} L ${pt(r0, a1)} A ${r0} ${r0} 0 0 0 ${pt(r0, a0)} Z`;
  }
  function pickColor(c: string) {
    const s = wheelFor ? byKey(wheelFor) : undefined;
    if (s) choose(s, c);
    wheelFor = null;
    hover = -1;
  }

  async function load() {
    view = null;
    pending = {};
    error = "";
    try {
      profiles = await prefsEngineProfiles();
      // On this computer: edit the first profile until another is picked.
      if (!onStick && !entries.some((e) => e.id === editing)) editing = entries[0]?.id ?? "";
      if (!target) {
        error = "No Engine DJ profile found: Engine DJ has none on this computer yet and no stick is plugged in.";
        return;
      }
      view = await prefsEngineRead(target);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void editing;
    void load();
  });

  function choose(s: EngineSetting, value: Value) {
    const next = { ...pending };
    if (value === s.value) delete next[s.key];
    else next[s.key] = value;
    pending = next;
  }

  async function run(work: string, fn: () => Promise<void>) {
    busy = true;
    error = "";
    try {
      await track(work, fn());
      await load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const save = () =>
    run("Saving Engine DJ profile…", async () => {
      const changes = Object.entries(pending).map(([key, value]) => ({ key, value }));
      if (!target) return;
      await prefsEngineWrite(target, changes);
      flash(`Saved ${changes.length} setting${changes.length === 1 ? "" : "s"} to ${placeName}. The old file is backed up.`, 6000);
    });

  /** Pick a profile for the stick: it goes straight on the stick. */
  async function useProfile(name: string) {
    if (!stick || !name || name === view?.matching_profile) return;
    await run("Putting the profile on the stick…", async () => {
      await prefsEngineUse(stick, name);
      flash(`${stickName} now has the profile "${name}". Its old profile is backed up.`, 6000);
    });
  }

  const saveAs = () =>
    run("Saving the profile…", async () => {
      if (!stick) return;
      await prefsEngineSaveAs(stick, newName);
      flash(`Saved ${stickName}'s settings as the profile "${newName.trim()}" in Engine DJ.`, 6000);
      newName = "";
    });

  // Colours are stored as #aarrggbb; the swatches show #rrggbb.
  const css = (c: string) => `#${c.slice(3)}`;
</script>

<div class="engine" class:engine-look={ui.engineStyle === "engine"}>
  {#if error}<p class="banner error">{error}</p>{/if}
  <div class="bar">
    <label for="profile">Profile</label>
    {#if onStick}
      <!-- Always opens on the stick's own profile (what is loaded below); picking a named one puts it on the stick. -->
      <select
        id="profile"
        value=""
        disabled={busy || !view}
        onchange={(e) => {
          const name = e.currentTarget.value;
          e.currentTarget.value = "";
          void useProfile(name);
        }}
      >
        <option value="">{stickName}{view?.matching_profile ? ` (same as ${view.matching_profile})` : ""}</option>
        {#each view?.computer_profiles ?? [] as p (p)}<option value={p}>{p}</option>{/each}
      </select>
    {:else}
      <select id="profile" bind:value={editing} disabled={busy}>
        {#each entries as e (e.id)}<option value={e.id}>{e.label}</option>{/each}
      </select>
    {/if}
    <span class="grow"></span>
    {#if view}
      <button class="primary" onclick={save} disabled={busy || !changed}>Save{changed ? ` ${changed} change${changed === 1 ? "" : "s"}` : ""}</button>
      <button class="secondary" onclick={() => (pending = {})} disabled={busy || !changed}>Discard</button>
    {/if}
  </div>
  {#if view}
    {#if onStick}
      <div class="bar">
        <span class="grow"></span>
        <input type="text" placeholder="Save these settings as a profile…" bind:value={newName} disabled={busy} maxlength="64" />
        <button class="secondary" onclick={saveAs} disabled={busy || !newName.trim()}>Save as profile</button>
      </div>
    {/if}
    <p class="muted note">
      {#if onStick}
        Picking a profile puts it on the stick at once; changes you save here change the stick's own copy only. Engine DJ must be closed.
      {:else}
        These are Engine DJ's own profiles on this computer. Engine DJ must be closed to save.
      {/if}
    </p>
    {#each pages as g (g.name)}
      <h3>{g.name}</h3>
      {#each g.settings as s (s.key)}
        <div class="row" class:edited={s.key in pending}>
          <span class="name">{s.label}</span>
          {#if s.slider && s.kind === "choice" && s.choices.length}
            {@const at = Math.max(0, s.choices.indexOf(String(shown(s))))}
            <span class="slider">
              <input
                type="range"
                min="0"
                max={s.choices.length - 1}
                step="1"
                value={at}
                disabled={busy}
                aria-label={s.label}
                oninput={(e) => choose(s, s.choices[e.currentTarget.valueAsNumber])}
              />
              <span class="val">{shown(s)}</span>
            </span>
          {:else if s.slider && s.kind === "number"}
            {@const max = Math.max(90, Number(shown(s)))}
            <span class="slider">
              <input type="range" min="0" {max} step="1" value={Number(shown(s))} disabled={busy} aria-label={s.label} oninput={(e) => choose(s, e.currentTarget.valueAsNumber)} />
              <span class="val">{shown(s)}s</span>
            </span>
          {:else if s.kind === "choice" && s.key === "Product"}
            <select value={String(shown(s))} disabled={busy} aria-label={s.label} onchange={(e) => choose(s, e.currentTarget.value)}>
              {#each s.choices as c (c)}<option value={c}>{c}</option>{/each}
            </select>
          {:else}
            <span class="cells">
              {#if s.kind === "toggle"}
                <button class:on={shown(s) === false} onclick={() => choose(s, false)} disabled={busy}>{s.off_on?.[0] ?? "Off"}</button>
                <button class:on={shown(s) === true} onclick={() => choose(s, true)} disabled={busy}>{s.off_on?.[1] ?? "On"}</button>
              {:else if s.kind === "choice" && s.choices.length}
                {#each s.choices as c (c)}
                  <button class:on={shown(s) === c} onclick={() => choose(s, c)} disabled={busy}>{c}</button>
                {/each}
                {#if !s.choices.includes(String(shown(s)))}<span class="tag">{shown(s)}</span>{/if}
              {:else if s.kind === "number"}
                <input type="number" min="0" value={shown(s)} disabled={busy} onchange={(e) => choose(s, Math.round(e.currentTarget.valueAsNumber))} />
              {:else}
                <span class="tag" title="OpenCrate doesn't know this setting's other values yet, so it only shows it.">{shown(s)}</span>
              {/if}
            </span>
          {/if}
        </div>
      {/each}
      {#if g.name === DECK_COLORS}
        <div class="deck" style:--cols={deckGrid.columns.length}>
          <span></span>
          {#each deckGrid.columns as c (c)}<span class="colhead">{c}</span>{/each}
          {#each deckGrid.rows as r (r.name)}
            <span class="rowhead">{r.name}</span>
            {#each r.keys as key (key)}
              {@const s = byKey(key)}
              {#if s}
                <button class="cell" class:edited={key in pending} style:background={css(colorOf(key))} disabled={busy} aria-label={`${r.name} colour`} onclick={() => (wheelFor = key)}>⌄</button>
              {:else}
                <span class="cell none"></span>
              {/if}
            {/each}
          {/each}
        </div>
      {/if}
    {/each}
  {:else if !error}
    <p class="muted pad">Reading the profile…</p>
  {/if}
</div>

{#if wheelFor}
  <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
  <div class="backdrop" onclick={(e) => e.target === e.currentTarget && (wheelFor = null)} onkeydown={(e) => e.key === "Escape" && (wheelFor = null)} role="presentation">
    <svg class="wheel" viewBox="-104 -104 208 208" role="group" aria-label="Pick a colour">
      {#each view?.palette ?? [] as c, i (c)}
        <path
          d={segment(i)}
          fill={css(c)}
          class:current={colorOf(wheelFor) === c}
          role="button"
          tabindex="0"
          aria-label={NAMES[i]}
          onmouseenter={() => (hover = i)}
          onmouseleave={() => (hover = -1)}
          onclick={() => pickColor(c)}
          onkeydown={(e) => e.key === "Enter" && pickColor(c)}
        />
      {/each}
      <circle r="48" fill="var(--panel)" pointer-events="none" />
      <text class="center" text-anchor="middle" dominant-baseline="middle" pointer-events="none">{hover >= 0 ? NAMES[hover] : "Select"}</text>
    </svg>
  </div>
{/if}

<svelte:window onkeydown={(e) => e.key === "Escape" && (wheelFor = null)} />

<style>
  .engine {
    padding-bottom: 24px;
  }
  .bar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 10px 0 4px;
    flex-wrap: wrap;
  }
  .grow {
    flex: 1;
  }
  .note {
    margin: 0 0 8px;
    font-size: 12px;
  }
  /* OpenCrate's own look (as the Rekordbox settings); .engine-look copies Engine DJ's window. */
  h3 {
    margin: 18px 0 6px;
    font-size: 12px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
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
  .cells {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    justify-content: flex-end;
  }
  .cells button {
    font-size: 12px;
    padding: 3px 10px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    border-radius: 3px;
    cursor: pointer;
  }
  .cells button:hover:not(.on) {
    background: var(--hover);
  }
  .cells button.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
    font-weight: 500;
  }
  .cells input[type="number"] {
    width: 80px;
  }
  .slider {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 280px;
  }
  .slider input {
    flex: 1;
    accent-color: var(--accent);
  }
  .val {
    min-width: 44px;
    text-align: right;
    font-size: 12px;
    font-weight: 600;
  }
  .tag {
    font-size: 11px;
    color: var(--muted);
    align-self: center;
  }

  .engine-look h3 {
    margin-top: 22px;
    font-size: 15px;
    font-weight: 400;
    letter-spacing: 0.02em;
  }
  .engine-look .row {
    min-height: 40px;
    padding: 0 0 0 12px;
    margin-bottom: 3px;
    border-bottom: 0;
  }
  .engine-look .name {
    font-size: 14px;
  }
  .engine-look .cells {
    flex-wrap: nowrap;
    gap: 0;
    align-self: stretch;
  }
  .engine-look .cells button {
    min-width: 92px;
    padding: 0 10px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    font-size: 14px;
    font-weight: 400;
    border-radius: 0;
  }
  .engine-look .cells button.on {
    background: transparent;
    color: var(--accent);
    border-bottom-color: var(--accent);
  }
  .engine-look .cells input[type="number"] {
    align-self: center;
    margin-right: 10px;
  }
  .engine-look .slider {
    width: 320px;
    gap: 14px;
    padding-right: 12px;
  }
  .engine-look .val {
    color: var(--accent);
    font-size: 14px;
    font-weight: 400;
  }
  .row > select {
    margin-right: 10px;
    min-width: 200px;
  }
  /* Deck colours: a grid of coloured cells, as in Engine DJ. */
  .deck {
    display: grid;
    grid-template-columns: 90px repeat(var(--cols), minmax(0, 1fr));
    gap: 5px;
    align-items: center;
    padding: 12px 0 0;
  }
  .colhead {
    text-align: center;
    font-size: 13px;
    color: var(--muted);
    padding-bottom: 4px;
  }
  .rowhead {
    font-size: 14px;
  }
  .cell {
    height: 32px;
    border: 0;
    border-radius: 3px;
    color: rgba(255, 255, 255, 0.8);
    font-size: 16px;
    cursor: pointer;
  }
  .engine-look .cell {
    height: 46px;
    border-radius: 0;
  }
  .cell:hover:not(:disabled) {
    filter: brightness(1.12);
  }
  .cell.edited {
    outline: 2px solid var(--text);
    outline-offset: -2px;
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.55);
  }
  .wheel {
    width: min(420px, 80vmin);
    height: auto;
  }
  .wheel path {
    cursor: pointer;
    stroke: var(--bg);
    stroke-width: 0.6;
  }
  .wheel path:hover {
    filter: brightness(1.15);
  }
  .wheel path.current {
    stroke: var(--text);
    stroke-width: 2.4;
  }
  .center {
    fill: var(--text);
    font-size: 13px;
    font-weight: 600;
  }
  .pad {
    padding: 8px 0;
  }
</style>
