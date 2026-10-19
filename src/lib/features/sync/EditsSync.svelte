<script lang="ts">
  // Save cues and beatgrids edited in Krate into Engine DJ: every edited
  // track with what Engine has for it, tick the ones to save, save. A
  // verified backup of the Engine library is always taken first.
  import { onMount } from "svelte";
  import { track } from "$lib/status.svelte";
  import { djApps, type AppId, type AppInfo } from "$lib/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import {
    editsApply,
    editsList,
    editsPreview,
    engineRunning,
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
  let toApp: AppId | null = $state("engine_dj");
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

  // Only Engine DJ libraries can take edits so far.
  function toUnavailable(a: AppInfo): string | null {
    return a.id === "engine_dj" ? null : "coming later";
  }

  type Status =
    | { kind: "change"; t: EditedTrack }
    | { kind: "same" }
    | { kind: "missing" }
    | { kind: "unanalysed" }
    | { kind: "unknown" };
  const status = $derived.by(() => {
    const m = new Map<string, Status>();
    const s = preview?.summary;
    if (!s) return m;
    for (const t of s.tracks) m.set(t.location, { kind: "change", t });
    for (const l of s.not_in_library) m.set(l, { kind: "missing" });
    for (const l of s.not_analysed) m.set(l, { kind: "unanalysed" });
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
      const p = await editsPreview(toPath);
      preview = p;
      // Everything that would change starts ticked.
      ticked = new Set(p.summary.tracks.map((t) => t.location));
      running = await engineRunning();
    } catch (e) {
      preview = null;
      error = String(e);
    } finally {
      checking = false;
    }
  }
  $effect(() => {
    void toPath;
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
    running = await engineRunning();
    if (running) {
      error = "Engine DJ is open. Close it, then save again.";
      return;
    }
    busy = "Backing up and saving…";
    error = "";
    try {
      result = await track(
        "Saving cue & grid edits…",
        editsApply(toPath, selected.map((f) => f.location), preview.summary),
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
    if (f.edits.beatgrid) parts.push("beatgrid");
    return parts.join(" · ");
  }
  const gridWord = { unchanged: "", added: "grid added", replaced: "grid replaced" } as const;
  function when(utc: string): string {
    const d = new Date(utc.replace(" ", "T") + "Z");
    return isNaN(+d) ? "" : d.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  }
  const memorySkipped = $derived(
    selected.reduce((n, f) => n + (f.edits.cues?.filter((c) => c.slot === null).length ?? 0), 0),
  );
</script>

<div class="edits">
  <div class="options">
    <h2>Cue & grid edits</h2>
    <p class="hint">
      Hot cues and beatgrids you edited in Krate's player. They're kept in Krate until you save them into your DJ
      library here.
    </p>
    <LibraryPicker label="To" {apps} unavailable={toUnavailable} bind:app={toApp} bind:path={toPath} />

    <h3>What's saved</h3>
    <ul class="rules">
      <li>Krate's hot cues <b>replace</b> Engine's for that track.</li>
      <li>Memory cues stay in Krate: Engine DJ has none.</li>
      <li>The beatgrid replaces Engine's. Loops aren't touched.</li>
      <li>MP3 timing is converted to Engine's (the same rule as Sync).</li>
    </ul>

    <div class="actions">
      <button class="primary" onclick={save} disabled={busy !== "" || checking || selected.length === 0}>
        {busy || `Save ${selected.length} track${selected.length === 1 ? "" : "s"} to Engine DJ`}
      </button>
    </div>
    {#if memorySkipped}
      <p class="hint">{memorySkipped} memory cue{memorySkipped === 1 ? "" : "s"} in the ticked tracks stay in Krate.</p>
    {/if}
    <p class="hint">A verified backup of the Engine library is always made before saving.</p>
  </div>

  <section class="results">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if running}<p class="banner error">Engine DJ is open. Close it before saving.</p>{/if}
    {#if result}
      <p class="banner ok">
        Saved {result.summary.tracks.length} track{result.summary.tracks.length === 1 ? "" : "s"}. Engine DJ shows the
        new cues and grids next time it loads them.
        <button class="link" onclick={onshowbackups}>View backups</button>
      </p>
    {/if}

    {#if !loaded}
      <p class="muted">Loading…</p>
    {:else if files.length === 0}
      <div class="empty">
        <p>No cue or grid edits yet.</p>
        <p class="muted">Edit a track's hot cues or beatgrid in the player; it shows up here to save into Engine DJ.</p>
      </div>
    {:else}
      <div class="head">
        <span>
          {files.length} edited track{files.length === 1 ? "" : "s"}{#if preview}: {saveable.length} to save, {files.length - saveable.length} up to date or not saveable{/if}
        </span>
        {#if checking}<span class="muted">Comparing with Engine DJ…</span>{/if}
      </div>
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
            <th>Edited in Krate</th>
            <th>In Engine DJ</th>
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
                  <span class="chg">
                    {#if st.t.hot_cues_before !== st.t.hot_cues_after || st.t.beatgrid === "unchanged"}Hot cues {st.t.hot_cues_before} → {st.t.hot_cues_after}{:else}Hot cues changed{/if}{#if st.t.beatgrid !== "unchanged"}, {gridWord[st.t.beatgrid]}{/if}
                  </span>
                {:else if st.kind === "same"}
                  <span class="muted">Up to date</span>
                {:else if st.kind === "missing"}
                  <span class="warn" title="Add the track to Engine DJ (or sync it) first">Not in this library</span>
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
