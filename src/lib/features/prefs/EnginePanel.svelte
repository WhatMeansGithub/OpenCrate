<script lang="ts">
  // An Engine DJ profile: the one on a stick (Engine Library/user.profile,
  // what the player reads) or a named one of Engine DJ's on this computer.
  // Change and save (old file backed up first). For the stick: put one of
  // Engine DJ's profiles on it, or save its settings as a new profile.
  import { ask } from "@tauri-apps/plugin-dialog";
  import { flash, track } from "$lib/status.svelte";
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

  let { stick, stickName }: { stick: string | null; stickName: string } = $props();

  /** "" = the stick's own profile, else the name of a profile on this computer. */
  let which = $state("");
  let profiles = $state<string[]>([]);
  const onStick = $derived(which === "" && stick !== null);
  const target = $derived<EngineTarget | null>(onStick ? { kind: "Stick", path: stick! } : which ? { kind: "Profile", name: which } : null);
  const placeName = $derived(onStick ? stickName : `the profile "${which}"`);

  type Value = EngineSetting["value"];
  let view = $state<EngineView | null>(null);
  let error = $state("");
  let busy = $state(false);
  let pending = $state<Record<string, Value>>({});
  let useProfile = $state("");
  let newName = $state("");

  const changed = $derived(Object.keys(pending).length);
  const shown = (s: EngineSetting) => (s.key in pending ? pending[s.key] : s.value);
  const GROUPS = ["Playback", "Cues/Loops", "Display", "Safety", "Library", "Deck colors", "Other"];
  /** The settings by page, in the order of Engine DJ's window. */
  const pages = $derived(
    GROUPS.map((name) => ({ name, settings: (view?.settings ?? []).filter((s) => s.group === name) })).filter((g) => g.settings.length),
  );

  async function load() {
    view = null;
    pending = {};
    error = "";
    useProfile = "";
    try {
      profiles = await prefsEngineProfiles();
      // Without a stick (or after it's gone) fall back to a profile on this computer.
      if (!stick && !which) which = profiles[0] ?? "";
      if (which && !profiles.includes(which)) which = stick ? "" : (profiles[0] ?? "");
      if (!target) {
        error = "Plug in an Engine DJ stick, or set up Engine DJ on this computer, to edit a profile.";
        return;
      }
      view = await prefsEngineRead(target);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void stick;
    void which;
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

  async function use() {
    if (!stick) return;
    const ok = await ask(`Put the settings of the profile "${useProfile}" on ${stickName}? Its current profile is backed up first.`, {
      title: "Use this profile?",
      okLabel: "Use profile",
    });
    if (ok) await run("Copying the profile…", () => prefsEngineUse(stick!, useProfile));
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

<div class="engine">
  {#if error}<p class="banner error">{error}</p>{/if}
  <div class="bar">
    <label for="which">Profile</label>
    <select id="which" bind:value={which} disabled={busy}>
      {#if stick}<option value="">{stickName} (USB stick)</option>{/if}
      {#each profiles as p (p)}<option value={p}>{p} (on this computer)</option>{/each}
    </select>
  </div>
  {#if view}
    <div class="bar">
      <button class="primary" onclick={save} disabled={busy || !changed}>Save{changed ? ` ${changed} change${changed === 1 ? "" : "s"}` : ""}</button>
      <button onclick={() => (pending = {})} disabled={busy || !changed}>Discard</button>
      <span class="grow"></span>
      {#if onStick && view.computer_profiles.length}
        <select bind:value={useProfile} disabled={busy} aria-label="Use a profile from this computer">
          <option value="">Use profile…</option>
          {#each view.computer_profiles as p (p)}<option value={p}>{p}</option>{/each}
        </select>
        <button onclick={use} disabled={busy || !useProfile}>Use</button>
      {/if}
      {#if onStick}
        <input type="text" placeholder="Save as profile…" bind:value={newName} disabled={busy} maxlength="64" />
        <button onclick={saveAs} disabled={busy || !newName.trim()}>Save as</button>
      {/if}
    </div>
    <p class="muted note">Engine DJ must be closed to save. A stick holds one profile, without a name; named profiles live on this computer. To try a change safely, edit a profile on this computer and pick it in Engine DJ.</p>
    {#each pages as g (g.name)}
      <h3>{g.name}</h3>
      {#each g.settings as s (s.key)}
      <div class="row" class:edited={s.key in pending}>
        <span class="name">{s.label}</span>
        <span class="choices">
          {#if s.kind === "toggle"}
            <button class:on={shown(s) === false} onclick={() => choose(s, false)} disabled={busy}>{s.off_on?.[0] ?? "Off"}</button>
            <button class:on={shown(s) === true} onclick={() => choose(s, true)} disabled={busy}>{s.off_on?.[1] ?? "On"}</button>
          {:else if s.kind === "choice" && s.choices.length}
            {#each s.choices as c (c)}
              <button class:on={shown(s) === c} onclick={() => choose(s, c)} disabled={busy}>{c}</button>
            {/each}
            {#if !s.choices.includes(String(shown(s)))}<span class="tag">{shown(s)}</span>{/if}
          {:else if s.kind === "number"}
            <input type="number" value={shown(s)} disabled={busy} onchange={(e) => choose(s, Math.round(e.currentTarget.valueAsNumber))} />
          {:else if s.kind === "color"}
            {#each view.palette as c (c)}
              <button class="swatch" class:on={shown(s) === c} style:background={css(c)} aria-label={css(c)} onclick={() => choose(s, c)} disabled={busy}></button>
            {/each}
          {:else}
            <span class="tag" title="OpenCrate doesn't know this setting's other values yet, so it only shows it.">{shown(s)}</span>
          {/if}
        </span>
      </div>
      {/each}
    {/each}
  {:else if !error}
    <p class="muted pad">Reading the profile…</p>
  {/if}
</div>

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
  .choices button.swatch {
    width: 26px;
    height: 22px;
    padding: 0;
    border: 2px solid transparent;
  }
  .choices button.swatch.on {
    border-color: var(--text);
  }
  .choices input[type="number"] {
    width: 80px;
  }
  .tag {
    font-size: 12px;
    color: var(--muted);
    align-self: center;
  }
  .pad {
    padding: 8px 0;
  }
</style>
