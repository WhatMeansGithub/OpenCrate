<script lang="ts">
  // Save cues and beatgrids edited in OpenCrate into Engine DJ or Rekordbox:
  // every edited track with what that library has for it, tick the ones to
  // save, save. A verified backup of the library is always taken first.
  import { onMount } from "svelte";
  import { track } from "$lib/status.svelte";
  import { djApps, runningApps, type AppId, type AppInfo } from "$lib/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import {
    editsApply,
    editsList,
    editsPreview,
    type EditedFile,
    type EditedTrack,
    type EditsPreview,
    type EditsResult,
  } from "./api";

  interface Props {
    onshowbackups: () => void;
    onsynced: () => void;
    /** Number of edited tracks, for the mode switch. */
    count?: number;
  }
  let { onshowbackups, onsynced, count = $bindable(0) }: Props = $props();

  let apps: AppInfo[] = $state([]);
  let toApp = $state<AppId | null>("engine_dj");
  let toPath: string | null = $state(null);

  let files: EditedFile[] = $state([]);
  let loaded = $state(false);
  let preview: EditsPreview | null = $state(null);
  let checking = $state(false);
  let ticked: Set<string> = $state(new Set());
  let busy = $state("");
  let error = $state("");
  let running = $state(false);
  let result: EditsResult | null = $state(null);

  onMount(async () => {
    try {
      [apps, files] = await Promise.all([djApps(), editsList()]);
      count = files.length;
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  });

  // Engine DJ (local or USB) and Rekordbox's database take edits.
  function toUnavailable(a: AppInfo): string | null {
    return a.id === "engine_dj" || a.id === "rekordbox_db" ? null : "can't be written";
  }
  const rekordbox = $derived(toApp === "rekordbox_db");
  const appName = $derived(rekordbox ? "Rekordbox" : "Engine DJ");
  async function appRunning(): Promise<boolean> {
    const r = await runningApps().catch(() => ({ rekordbox: false, engine: false }));
    return rekordbox ? r.rekordbox : r.engine;
  }

  type Status =
    | { kind: "change"; t: EditedTrack }
    | { kind: "same" }
    | { kind: "missing" }
    | { kind: "unanalysed" }
    | { kind: "grid" }
    | { kind: "unknown" };
  const status = $derived.by(() => {
    const m = new Map<string, Status>();
    const s = preview?.summary;
    if (!s) return m;
    for (const t of s.tracks) m.set(t.location, { kind: "change", t });
    for (const l of s.not_in_library) m.set(l, { kind: "missing" });
    for (const l of s.not_analysed) m.set(l, { kind: "unanalysed" });
    // Rekordbox: a grid edit for a track Rekordbox hasn't analysed has
    // nowhere to go (no analysis file).
    for (const l of s.grids_not_saved) if (!m.has(l)) m.set(l, { kind: "grid" });
    return m;
  });
  const statusOf = (f: EditedFile): Status =>
    preview ? (status.get(f.location) ?? { kind: "same" }) : { kind: "unknown" };
  const saveable = $derived(files.filter((f) => statusOf(f).kind === "change"));
  const selected = $derived(saveable.filter((f) => ticked.has(f.location)));

  // Compare with the chosen library whenever it changes (read-only).
  async function check() {
    if (!toPath) {
      preview = null;
      return;
    }
    checking = true;
    error = "";
    try {
      const p = await editsPreview(toApp ?? "engine_dj", toPath);
      preview = p;
      // Everything that would change starts ticked.
      ticked = new Set(p.summary.tracks.map((t) => t.location));
      running = await appRunning();
    } catch (e) {
      preview = null;
      error = String(e);
    } finally {
      checking = false;
    }
  }
  $effect(() => {
    void [toApp, toPath];
    result = null;
    if (loaded && files.length) void check();
  });

  function toggle(loc: string, on: boolean) {
    const next = new Set(ticked);
    if (on) next.add(loc);
    else next.delete(loc);
    ticked = next;
  }
  function tickAll(on: boolean) {
    ticked = new Set(on ? saveable.map((f) => f.location) : []);
  }

  async function save() {
    if (!preview || selected.length === 0) return;
    running = await appRunning();
    if (running) {
      error = `${appName} is open. Close it, then save again.`;
      return;
    }
    busy = "Backing up and saving…";
    error = "";
    try {
      result = await track(
        "Saving cue & grid edits…",
        editsApply(toApp ?? "engine_dj", toPath, selected.map((f) => f.location), preview.summary),
      );
      onsynced();
      const saved = result;
      await check();
      result = saved;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  function cueText(f: EditedFile): string {
    const parts: string[] = [];
    const cues = f.edits.cues;
    if (cues) {
      const hot = cues.filter((c) => c.slot !== null).length;
      const mem = cues.length - hot;
      parts.push(`${hot} hot cue${hot === 1 ? "" : "s"}`);
      if (mem) parts.push(`${mem} memory`);
    }
    if (f.edits.loops) parts.push(`${f.edits.loops.length} loop${f.edits.loops.length === 1 ? "" : "s"}`);
    if (f.edits.beatgrid) parts.push("beatgrid");
    return parts.join(" · ");
  }
  const gridWord = { unchanged: "", added: "grid added", replaced: "grid replaced" } as const;
  function when(utc: string): string {
    const d = new Date(utc.replace(" ", "T") + "Z");
    return isNaN(+d) ? "" : d.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  }
  // Engine DJ has no memory cues: they stay in OpenCrate.
  const memorySkipped = $derived(
    rekordbox ? 0 : selected.reduce((n, f) => n + (f.edits.cues?.filter((c) => c.slot === null).length ?? 0), 0),
  );
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  function changeText(t: EditedTrack, f: EditedFile): string {
    const parts: string[] = [];
    if (t.hot_cues_before !== t.hot_cues_after) {
      parts.push(`Hot cues ${t.hot_cues_before} → ${t.hot_cues_after}`);
    }
    if (rekordbox && t.memory_cues_before !== t.memory_cues_after) {
      parts.push(`memory cues ${t.memory_cues_before} → ${t.memory_cues_after}`);
    }
    if (f.edits.loops && t.loops_before !== t.loops_after) {
      parts.push(`loops ${t.loops_before} → ${t.loops_after}`);
    }
    if (parts.length === 0) parts.push(f.edits.cues || f.edits.loops ? "Cues or loops changed" : "");
    if (t.loops_replaced) parts.push(`${plural(t.loops_replaced, "hot loop")} replaced`);
    if (t.beatgrid !== "unchanged") parts.push(gridWord[t.beatgrid]);
    if (preview?.summary.grids_not_saved.includes(t.location)) parts.push("grid not saved (not analysed in Rekordbox)");
    return parts.filter(Boolean).join(", ");
  }
</script>

<div class="edits">
  <div class="options">
    <h2>Cue & grid edits</h2>
    <p class="hint">
      Hot cues, memory cues, loops and beatgrids you edited in OpenCrate's player. They're kept in OpenCrate until you save them
      into your DJ library here.
    </p>
    <LibraryPicker label="To" {apps} unavailable={toUnavailable} bind:app={toApp} bind:path={toPath} />

    <h3>What's saved</h3>
    <ul class="rules">
      {#if rekordbox}
        <li>OpenCrate's hot cues and memory cues <b>replace</b> Rekordbox's for that track.</li>
        <li>
          Loops saved in OpenCrate replace Rekordbox's: hot loops keep their pad, others become memory loops. Without loop
          edits, Rekordbox's loops stay, except a hot loop on a pad that now holds a OpenCrate hot cue.
        </li>
        <li>
          The beatgrid replaces Rekordbox's, in the track's analysis files (backed up with the library). Tracks
          Rekordbox hasn't analysed yet can't take a grid.
        </li>
        <li>Colours OpenCrate can match exactly are kept; others become Rekordbox's default green for now.</li>
      {:else}
        <li>OpenCrate's hot cues <b>replace</b> Engine's for that track.</li>
        <li>Memory cues stay in OpenCrate: Engine DJ has none.</li>
        <li>The beatgrid replaces Engine's.</li>
        <li>Loops saved in OpenCrate replace Engine's (its 8 loop pads, in time order). Without loop edits, Engine's loops stay.</li>
        <li>MP3 timing is converted to Engine's (the same rule as Sync).</li>
      {/if}
    </ul>

    <div class="actions">
      <button class="primary" onclick={save} disabled={busy !== "" || checking || selected.length === 0}>
        {busy || `Save ${plural(selected.length, "track")} to ${appName}`}
      </button>
    </div>
    {#if memorySkipped}
      <p class="hint">{memorySkipped} memory cue{memorySkipped === 1 ? "" : "s"} in the ticked tracks stay in OpenCrate.</p>
    {/if}
    <p class="hint">A verified backup of the {appName} library is always made before saving. {appName} must be closed.</p>
  </div>

  <section class="results">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if running}<p class="banner error">{appName} is open. Close it before saving.</p>{/if}
    {#if preview?.summary.cloud_sync}
      <p class="banner warn">
        This Rekordbox library uses Cloud Library Sync. Rekordbox will send the saved cues to your other computers the
        next time it syncs.
      </p>
    {/if}
    {#if result}
      <p class="banner ok">
        Saved {plural(result.summary.tracks.length, "track")}. {appName} shows the new cues next time it opens.
        <button class="link" onclick={onshowbackups}>View backups</button>
      </p>
    {/if}

    {#if !loaded}
      <p class="muted">Loading…</p>
    {:else if files.length === 0}
      <div class="empty">
        <p>No cue or grid edits yet.</p>
        <p class="muted">Edit a track's cues, loops or beatgrid in the player; it shows up here to save into your DJ app.</p>
      </div>
    {:else}
      <div class="head">
        <span>
          {files.length} edited track{files.length === 1 ? "" : "s"}{#if preview}: {saveable.length} to save, {files.length - saveable.length} up to date or not saveable{/if}
        </span>
        {#if checking}<span class="muted">Comparing with {appName}…</span>{/if}
      </div>
      {#if preview && preview.summary.loops_not_saved > 0}
        <p class="hint">
          {plural(preview.summary.loops_not_saved, "loop")} won't fit: Engine DJ has 8 loop pads per track.
        </p>
      {/if}
      {#if preview && preview.summary.colors_approximated > 0}
        <p class="hint">
          {plural(preview.summary.colors_approximated, "cue")} will get the nearest Rekordbox colour: Rekordbox only
          has a fixed set of cue colours.
        </p>
      {/if}
      <table>
        <thead>
          <tr>
            <th class="tick">
              <input
                type="checkbox"
                aria-label="Tick all"
                disabled={saveable.length === 0}
                checked={saveable.length > 0 && selected.length === saveable.length}
                indeterminate={selected.length > 0 && selected.length < saveable.length}
                onchange={(e) => tickAll(e.currentTarget.checked)}
              />
            </th>
            <th>Track</th>
            <th>Edited in OpenCrate</th>
            <th>In {appName}</th>
            <th>Edited</th>
          </tr>
        </thead>
        <tbody>
          {#each files as f (f.location)}
            {@const st = statusOf(f)}
            <tr class:dim={st.kind !== "change" && st.kind !== "unknown"}>
              <td class="tick">
                <input
                  type="checkbox"
                  aria-label="Save {f.title}"
                  disabled={st.kind !== "change"}
                  checked={st.kind === "change" && ticked.has(f.location)}
                  onchange={(e) => toggle(f.location, e.currentTarget.checked)}
                />
              </td>
              <td class="track" title={f.location}>
                <span class="title">{f.title}</span>
                {#if f.artist}<span class="muted">{f.artist}</span>{/if}
              </td>
              <td>{cueText(f)}</td>
              <td>
                {#if st.kind === "change"}
                  <span class="chg">{changeText(st.t, f)}</span>
                {:else if st.kind === "grid"}
                  <span class="warn" title="Analyse the track in Rekordbox first, then come back">Grid: not analysed in Rekordbox</span>
                {:else if st.kind === "same"}
                  <span class="muted">Up to date</span>
                {:else if st.kind === "missing"}
                  <span class="warn" title="Add the track to {appName} first">Not in this library</span>
                {:else if st.kind === "unanalysed"}
                  <span class="warn" title="Load the track in Engine DJ once, then come back">Not analysed in Engine yet</span>
                {:else}
                  <span class="muted">–</span>
                {/if}
              </td>
              <td class="muted when">{when(f.updated_at)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>
</div>

<style>
  .edits {
    display: grid;
    grid-template-columns: minmax(340px, 420px) 1fr;
    height: 100%;
    min-height: 0;
  }
  .options {
    border-right: 1px solid var(--border);
    background: var(--panel);
    padding: 16px 20px;
    overflow-y: auto;
    font-size: 13px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 10px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 20px 0 10px;
  }
  .rules {
    margin: 0;
    padding-left: 18px;
    color: var(--muted);
    font-size: 12px;
  }
  .rules li {
    margin-bottom: 4px;
  }
  .hint {
    color: var(--muted);
    font-size: 12px;
    margin: 0 0 10px;
  }
  .actions {
    margin: 18px 0 10px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 8px 16px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .results {
    padding: 16px 24px;
    overflow-y: auto;
    font-size: 13px;
    min-width: 0;
  }
  .head {
    display: flex;
    gap: 14px;
    margin-bottom: 8px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    text-align: left;
    font-weight: 600;
    color: var(--muted);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    border-bottom: 1px solid var(--border);
    padding: 6px 8px;
  }
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  .tick {
    width: 24px;
  }
  .track {
    max-width: 320px;
  }
  .track span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .title {
    font-weight: 500;
  }
  tr.dim td:not(.tick) {
    opacity: 0.65;
  }
  .when {
    white-space: nowrap;
  }
  .empty {
    margin-top: 80px;
    text-align: center;
  }
  .muted {
    color: var(--muted);
  }
  .warn {
    color: var(--warn);
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
    margin: 0 0 12px;
  }
  .banner.error {
    background: var(--danger-bg);
  }
  .banner.ok {
    background: var(--accent-bg);
  }
  .banner.warn {
    background: var(--warn-bg, var(--accent-bg));
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    margin-left: 8px;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
  }
</style>
