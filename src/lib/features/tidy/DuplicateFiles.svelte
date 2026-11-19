<script lang="ts">
  // Duplicate files: audio files with identical content at different paths,
  // across every library on this computer. Reads files only; nothing here
  // changes a library or a file yet (docs/design/duplicate-files.md).
  import { isCancelled, setActivityText, trackRead, progressOf } from "$lib/status.svelte";
  import { onDestroy } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { ask } from "@tauri-apps/plugin-dialog";
  import {
    findDuplicateFiles,
    removeDuplicateFiles,
    stopDuplicateSearch,
    type DupGroup,
    type DupFile,
    type DupRemoveResult,
  } from "$lib/features/tidy/api";
  import { track } from "$lib/status.svelte";

  let groups = $state<DupGroup[] | null>(null);
  let running = $state(false);
  let error = $state("");
  let open: string | null = $state(null);
  /** Chosen keeper per group (index into files); default is the proposed one. */
  let keepOf: Record<string, number> = $state({});
  /** Groups the user switched off. */
  let off: Record<string, boolean> = $state({});
  let result: DupRemoveResult | null = $state(null);
  let removing = $state(false);

  const keeper = (g: DupGroup) => keepOf[g.sha256] ?? g.keep;
  const isOwn = (f: DupFile) => f.sources.includes("opencrate");
  const others = (f: DupFile) => f.sources.filter((k) => k !== "opencrate");
  /** The extra copies OpenCrate's library holds: only those can be removed for now. */
  const actionable = (g: DupGroup) => g.files.some((f, i) => i !== keeper(g) && isOwn(f));
  const picked = $derived((groups ?? []).filter((g) => actionable(g) && !off[g.sha256]));
  const pickedFiles = $derived(picked.reduce((n, g) => n + g.files.filter((f, i) => i !== keeper(g) && isOwn(f)).length, 0));
  const freeable = $derived(
    picked.reduce((n, g) => n + g.size * g.files.filter((f, i) => i !== keeper(g) && others(f).length === 0).length, 0),
  );

  function outcome(g: DupGroup, f: DupFile, i: number): string {
    if (i === keeper(g)) return "Keep";
    if (!isOwn(f)) return `Not yet (${names(others(f))})`;
    return others(f).length ? `Out of OpenCrate; file stays (${names(others(f))} lists it)` : "Out of OpenCrate, file to the Trash";
  }

  async function removePicked() {
    const items = picked.map((g) => ({
      keep_path: g.files[keeper(g)].path,
      remove_paths: g.files.filter((f, i) => i !== keeper(g) && isOwn(f)).map((f) => f.path),
    }));
    const ok = await ask(
      `Remove ${pickedFiles.toLocaleString()} extra ${pickedFiles === 1 ? "copy" : "copies"} from OpenCrate's library?\n\nTheir playlists, cues, rating and tags move to the copy that stays. Files no library lists any more go to the Trash (you can put them back from there). Rekordbox and Engine DJ are not changed.`,
      { title: "Remove duplicate files", kind: "warning" },
    );
    if (!ok) return;
    removing = true;
    error = "";
    try {
      result = await track("Removing duplicate files…", removeDuplicateFiles(items));
      groups = null; // the list is out of date: search again
    } catch (e) {
      error = String(e);
    } finally {
      removing = false;
    }
  }

  let unlisten: UnlistenFn | null = null;
  listen<{ done: number; total: number }>("dup-progress", (e) =>
    setActivityText(`Comparing files… ${e.payload.done.toLocaleString()} / ${e.payload.total.toLocaleString()}`, progressOf(e.payload.done, e.payload.total)),
  ).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  async function run() {
    running = true;
    error = "";
    result = null;
    keepOf = {};
    off = {};
    try {
      groups = await trackRead("Comparing files…", findDuplicateFiles(), () => void stopDuplicateSearch());
    } catch (e) {
      if (!isCancelled(e) && String(e) !== "Stopped") error = String(e);
    } finally {
      running = false;
    }
  }

  const label: Record<string, string> = {
    rekordbox_db: "Rekordbox",
    engine_dj: "Engine DJ",
    opencrate: "OpenCrate",
  };
  const names = (kinds: string[]) => kinds.map((k) => label[k] ?? k).join(", ");

  function size(bytes: number): string {
    if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1) + " GB";
    if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1) + " MB";
    return Math.max(1, Math.round(bytes / 1024)) + " KB";
  }
  const wasted = $derived(groups ? groups.reduce((n, g) => n + g.size * (g.files.length - 1), 0) : 0);
  const extra = $derived(groups ? groups.reduce((n, g) => n + g.files.length - 1, 0) : 0);
  const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const folder = (p: string) => p.slice(0, p.length - fileName(p).length);
</script>

<div class="dups">
  <div class="top">
    <button class="primary" onclick={run} disabled={running || removing}>{groups ? "Find again" : "Find duplicates"}</button>
    <button class="danger" onclick={removePicked} disabled={running || removing || !groups || pickedFiles === 0}>Remove copies{pickedFiles ? ` (${pickedFiles.toLocaleString()})` : ""}</button>
    {#if groups && !running}
      {#if groups.length === 0}
        <span class="muted">No identical files found.</span>
      {:else}
        <span class="muted">{groups.length.toLocaleString()} songs exist as identical copies · {extra.toLocaleString()} extra files · {size(wasted)} that could be freed</span>
      {/if}
    {:else}
      <span class="muted">Finds audio files that are exact copies of each other (same bytes), in Rekordbox, Engine DJ and OpenCrate. Reads files only; nothing is changed or removed.</span>
    {/if}
  </div>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if result}
    <p class="banner done">
      {result.trashed.length.toLocaleString()} file{result.trashed.length === 1 ? "" : "s"} moved to the Trash ·
      {(result.entries_removed + result.entries_repointed).toLocaleString()} OpenCrate entr{result.entries_removed + result.entries_repointed === 1 ? "y" : "ies"} merged
      {#if result.skipped.length}· {result.skipped.length} left in place: {result.skipped.slice(0, 3).map(([p, why]) => `${fileName(p)} (${why})`).join("; ")}{/if}.
      A copy of the library from before is in {result.record_folder}.
    </p>
  {/if}

  {#if groups && groups.length}
    <p class="muted note">
      The marked copy stays: a name without “-1” or “(1)”, then the one with more playlists, cues and rating, then the one added first. Click another copy to keep that one instead. For now only copies in OpenCrate's own library are removed; copies that only Rekordbox or Engine DJ list are left alone.
    </p>
    <ul class="groups">
      {#each groups.slice(0, 300) as g (g.sha256)}
        <li class="grp">
          <input type="checkbox" class="pick" disabled={!actionable(g)} checked={actionable(g) && !off[g.sha256]} onchange={(e) => (off[g.sha256] = !e.currentTarget.checked)} aria-label="Include this song" />
          <button class="head" onclick={() => (open = open === g.sha256 ? null : g.sha256)}>
            <b>{fileName(g.files[g.keep].path)}</b>
            <span class="muted">{g.files.length} copies · {size(g.size)} each</span>
          </button>
          {#if open === g.sha256}
            <table>
              <tbody>
                {#each g.files as f, i (f.path_key)}
                  <tr class:keep={i === keeper(g)} onclick={() => (keepOf[g.sha256] = i)}>
                    <td class="mark">{outcome(g, f, i)}</td>
                    <td class="path" title={f.path}><b>{fileName(f.path)}</b> <span class="muted">{folder(f.path)}</span></td>
                    <td class="muted">{names(f.sources)}</td>
                    <td class="muted">{f.playlists} playlist{f.playlists === 1 ? "" : "s"} · {f.cues} cue{f.cues === 1 ? "" : "s"}{f.rating ? ` · ${f.rating}★` : ""}</td>
                    <td class="muted">{f.date_added.slice(0, 10)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </li>
      {/each}
    </ul>
    {#if groups.length > 300}<p class="muted">…and {groups.length - 300} more songs.</p>{/if}
    <div class="row">
      <button class="primary big" onclick={removePicked} disabled={removing || pickedFiles === 0}>Remove {pickedFiles.toLocaleString()} {pickedFiles === 1 ? "copy" : "copies"}</button>
      <span class="muted">{picked.length.toLocaleString()} songs · {size(freeable)} to the Trash</span>
    </div>
  {/if}
</div>

<style>
  .dups {
    font-size: 13px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 14px;
  }
  .muted {
    color: var(--muted);
  }
  .note {
    margin: 0 0 10px;
  }
  .groups {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 14px;
  }
  .groups li.grp {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px;
  }
  .groups li table {
    flex-basis: 100%;
  }
  tr {
    cursor: pointer;
  }
  .banner.done {
    background: var(--hover, transparent);
    padding: 8px 12px;
    border-radius: 3px;
  }
  .groups li {
    border-bottom: 1px solid var(--border);
  }
  .head {
    flex: 1;
    display: flex;
    gap: 10px;
    align-items: baseline;
    width: 100%;
    text-align: left;
    background: none;
    border: 0;
    padding: 6px 4px;
    color: inherit;
    cursor: pointer;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    margin: 0 0 8px;
  }
  td {
    padding: 3px 8px;
    vertical-align: top;
  }
  td.path {
    word-break: break-all;
  }
  td.mark {
    width: 260px;
    color: var(--accent);
    font-weight: 600;
  }
  tr.keep {
    background: var(--hover, transparent);
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 3px;
  }
</style>
