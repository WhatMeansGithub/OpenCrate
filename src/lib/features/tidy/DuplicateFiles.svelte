<script lang="ts">
  // Duplicate files: audio files with identical content at different paths,
  // across every library on this computer. Reads files only; nothing here
  // changes a library or a file yet (docs/design/duplicate-files.md).
  import { isCancelled, setActivityText, trackRead, progressOf } from "$lib/status.svelte";
  import { onDestroy } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { findDuplicateFiles, stopDuplicateSearch, type DupGroup } from "$lib/features/tidy/api";

  let groups = $state<DupGroup[] | null>(null);
  let running = $state(false);
  let error = $state("");
  let open: string | null = $state(null);

  let unlisten: UnlistenFn | null = null;
  listen<{ done: number; total: number }>("dup-progress", (e) =>
    setActivityText(`Comparing files… ${e.payload.done.toLocaleString()} / ${e.payload.total.toLocaleString()}`, progressOf(e.payload.done, e.payload.total)),
  ).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  async function run() {
    running = true;
    error = "";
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
    <button class="primary" onclick={run} disabled={running}>{groups ? "Find again" : "Find duplicates"}</button>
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

  {#if groups && groups.length}
    <p class="muted note">
      The marked copy is the one OpenCrate would keep: a name without “-1” or “(1)”, then the one with more playlists, cues and rating, then the one added first. Removing the extra copies isn't built yet.
    </p>
    <ul class="groups">
      {#each groups.slice(0, 300) as g (g.sha256)}
        <li>
          <button class="head" onclick={() => (open = open === g.sha256 ? null : g.sha256)}>
            <b>{fileName(g.files[g.keep].path)}</b>
            <span class="muted">{g.files.length} copies · {size(g.size)} each</span>
          </button>
          {#if open === g.sha256}
            <table>
              <tbody>
                {#each g.files as f, i (f.path_key)}
                  <tr class:keep={i === g.keep}>
                    <td class="mark">{i === g.keep ? "Keep" : ""}</td>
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
  .groups li {
    border-bottom: 1px solid var(--border);
  }
  .head {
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
    width: 40px;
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
