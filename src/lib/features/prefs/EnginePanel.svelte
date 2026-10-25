<script lang="ts">
  // Engine DJ's profile on a stick (Engine Library/user.profile): the
  // settings the player reads. Change and save (old file backed up first),
  // put one of Engine DJ's profiles from this computer on the stick, or
  // save the stick's settings as a new profile on this computer.
  import { ask } from "@tauri-apps/plugin-dialog";
  import { flash, track } from "$lib/status.svelte";
  import {
    prefsEngineRead,
    prefsEngineSaveAs,
    prefsEngineUse,
    prefsEngineWrite,
    type EngineSetting,
    type EngineView,
  } from "./api";

  let { stick, stickName }: { stick: string; stickName: string } = $props();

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
      view = await prefsEngineRead(stick);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void stick;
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
      await prefsEngineWrite(stick, changes);
      flash(`Saved ${changes.length} setting${changes.length === 1 ? "" : "s"} to ${stickName}. The old file is backed up.`, 6000);
    });

  async function use() {
    const ok = await ask(`Put the settings of the profile "${useProfile}" on ${stickName}? Its current profile is backed up first.`, {
      title: "Use this profile?",
      okLabel: "Use profile",
    });
    if (ok) await run("Copying the profile…", () => prefsEngineUse(stick, useProfile));
  }

  const saveAs = () =>
    run("Saving the profile…", async () => {
      await prefsEngineSaveAs(stick, newName);
      flash(`Saved ${stickName}'s settings as the profile "${newName.trim()}" in Engine DJ.`, 6000);
      newName = "";
    });

  // Colours are stored as #aarrggbb; the picker works with #rrggbb.
  const toPicker = (c: string) => `#${c.slice(3)}`;
  const fromPicker = (old: string, c: string) => `#${old.slice(1, 3)}${c.slice(1)}`;
</script>

<div class="engine">
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if view}
    <div class="bar">
      <button class="primary" onclick={save} disabled={busy || !changed}>Save{changed ? ` ${changed} change${changed === 1 ? "" : "s"}` : ""}</button>
      <button onclick={() => (pending = {})} disabled={busy || !changed}>Discard</button>
      <span class="grow"></span>
      {#if view.computer_profiles.length}
        <select bind:value={useProfile} disabled={busy} aria-label="Use a profile from this computer">
          <option value="">Use profile…</option>
          {#each view.computer_profiles as p (p)}<option value={p}>{p}</option>{/each}
        </select>
        <button onclick={use} disabled={busy || !useProfile}>Use</button>
      {/if}
      <input type="text" placeholder="Save as profile…" bind:value={newName} disabled={busy} maxlength="64" />
      <button onclick={saveAs} disabled={busy || !newName.trim()}>Save as</button>
    </div>
    <p class="muted note">Engine DJ must be closed to save. A stick holds one profile, without a name; named profiles live on this computer.</p>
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
            <input type="color" value={toPicker(String(shown(s)))} disabled={busy} onchange={(e) => choose(s, fromPicker(String(s.value), e.currentTarget.value))} />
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
