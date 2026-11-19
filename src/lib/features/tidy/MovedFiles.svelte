<script lang="ts">
  // Moved files: songs whose file isn't where the libraries say. Search
  // chosen folders, review what was found, then point the libraries at it.
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import { isCancelled, progressOf, setActivityText, track } from "$lib/status.svelte";
  import {
    relocateApply, relocateCancel, relocateFolders, relocateScan, undoSwitch,
    type MovedMatch, type MovedProgress, type MovedScan, type MovedSwitch,
  } from "./api";

  interface Props {
    /** Called after the libraries changed (so lists refresh). */
    onchanged?: () => void | Promise<void>;
  }
  let { onchanged }: Props = $props();

  const ROW_H = 46;
  const VIEW_H = 400;

  let folders = $state<string[]>([]);
  let scan = $state<MovedScan | null>(null);
  let scanning = $state(false);
  let applying = $state(false);
  let undoing = $state(false);
  let error = $state("");
  let done = $state<MovedSwitch | null>(null);
  let refused = $state<[string, string][]>([]);
  let scrollTop = $state(0);
  /** Rows to move (by song id) and, for ambiguous ones, which candidate. */
  let ticked = $state(new Set<number>());
  let pick = $state(new Map<number, number>());
  let unlisten: UnlistenFn | null = null;

  const matches = $derived(scan?.matches ?? []);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - 4));
  const visible = $derived(matches.slice(first, first + Math.ceil(VIEW_H / ROW_H) + 8));
  const counts = $derived({
    certain: matches.filter((m) => m.confidence === "certain").length,
    probable: matches.filter((m) => m.confidence === "probable").length,
    ambiguous: matches.filter((m) => m.confidence === "ambiguous").length,
  });
  const busy = $derived(scanning || applying || undoing);

  onMount(async () => {
    unlisten = await listen<MovedProgress>("relocate-progress", (e) => {
      if (!scanning) return;
      const p = e.payload;
      setActivityText(
        p.phase === "folders" ? `Looking through folders… ${p.done.toLocaleString()} files` : `Matching ${p.done.toLocaleString()} of ${(p.total ?? 0).toLocaleString()} songs`,
        p.phase === "matching" && p.total ? progressOf(p.done, p.total) : null,
      );
    });
    try {
      folders = await relocateFolders();
    } catch (e) {
      error = String(e);
    }
  });
  onDestroy(() => unlisten?.());

  async function addFolder() {
    const picked = await open({ directory: true, multiple: true, title: "Folders to search for moved files" });
    if (!picked) return;
    const list = Array.isArray(picked) ? picked : [picked];
    folders = [...new Set([...folders, ...list])];
  }

  const chosenPath = (m: MovedMatch) => m.candidates[pick.get(m.track.id) ?? 0]?.path ?? "";

  async function find() {
    if (busy || !folders.length) return;
    scanning = true;
    error = "";
    done = null;
    refused = [];
    scan = null;
    try {
      const r = await track("Looking for moved files…", relocateScan(folders), () => void relocateCancel());
      if (r.cancelled) return;
      scan = r;
      scrollTop = 0;
      // Only certain matches start ticked.
      ticked = new Set(r.matches.filter((m) => m.confidence === "certain").map((m) => m.track.id));
      pick = new Map();
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      scanning = false;
    }
  }

  function toggle(m: MovedMatch) {
    const n = new Set(ticked);
    if (!n.delete(m.track.id)) n.add(m.track.id);
    ticked = n;
  }

  function choose(m: MovedMatch, index: number) {
    const p = new Map(pick);
    const n = new Set(ticked);
    if (index < 0) {
      p.delete(m.track.id);
      n.delete(m.track.id);
    } else {
      p.set(m.track.id, index);
      n.add(m.track.id);
    }
    pick = p;
    ticked = n;
  }

  function setAll(on: boolean, only?: MovedMatch["confidence"]) {
    const n = new Set(ticked);
    for (const m of matches) {
      if (only && m.confidence !== only) continue;
      // An ambiguous row needs a choice first.
      if (m.confidence === "ambiguous" && !pick.has(m.track.id)) continue;
      if (on) n.add(m.track.id);
      else n.delete(m.track.id);
    }
    ticked = n;
  }

  const moves = $derived(
    matches
      .filter((m) => ticked.has(m.track.id) && (m.confidence !== "ambiguous" || pick.has(m.track.id)))
      .map((m) => ({ old_location: m.track.location, new_location: chosenPath(m) })),
  );

  async function apply() {
    if (busy || !moves.length) return;
    applying = true;
    error = "";
    try {
      // A write: no ✕ (the backend can't stop between libraries safely).
      const r = await track(`Pointing ${moves.length} song${moves.length === 1 ? "" : "s"} at their files…`, relocateApply(moves));
      done = r.switch;
      refused = r.refused;
      // Rows that were made leave the list; refused ones stay.
      const stay = new Set(r.refused.map(([old]) => old));
      const sent = new Set(moves.map((m) => m.old_location));
      if (scan) scan = { ...scan, matches: scan.matches.filter((m) => !sent.has(m.track.location) || stay.has(m.track.location)) };
      ticked = new Set([...ticked].filter((id) => scan?.matches.some((m) => m.track.id === id)));
      window.dispatchEvent(new Event("krate:tracks-changed"));
      await onchanged?.();
    } catch (e) {
      error = String(e);
    } finally {
      applying = false;
    }
  }

  async function undo() {
    if (!done || busy) return;
    undoing = true;
    error = "";
    try {
      done = await undoSwitch(done.id);
      window.dispatchEvent(new Event("krate:tracks-changed"));
      await onchanged?.();
    } catch (e) {
      error = String(e);
    } finally {
      undoing = false;
    }
  }

  const label = (m: MovedMatch) => `${m.track.artist ? m.track.artist + " – " : ""}${m.track.title || m.track.location.split(/[\\/]/).pop()}`;
  const outcomes = (s: MovedSwitch): [string, MovedSwitch["own"]][] =>
    ([["OpenCrate", s.own], ["Rekordbox", s.rekordbox], ["Engine DJ", s.engine]] as [string, MovedSwitch["own"]][]).filter(([, o]) => o);
  const baseName = (p: string) => p.split(/[\\/]/).pop() ?? p;
</script>

<div class="moved">
  <p class="muted intro">
    Finds songs whose audio file was moved or renamed, so they show as missing in OpenCrate, Rekordbox or Engine DJ. Choose
    where to look; OpenCrate matches by file size and length and only ticks the ones it is sure of. Cues, grids, ratings and
    playlists stay with the song. Rekordbox and Engine DJ must be closed to apply.
  </p>

  <div class="folders">
    <span class="muted">Search in:</span>
    {#each folders as f (f)}
      <span class="chip" title={f}>
        {f}
        <button class="x" onclick={() => (folders = folders.filter((x) => x !== f))} aria-label="Remove {f}" disabled={busy}>×</button>
      </span>
    {/each}
    <button class="secondary compact" onclick={addFolder} disabled={busy}>Add folder…</button>
  </div>

  <div class="top">
    <button class="primary" onclick={find} disabled={busy || !folders.length}>{scan ? "Search again" : "Find moved files"}</button>
    {#if scan}
      <span class="muted">
        {scan.missing.toLocaleString()} missing · {scan.searched.toLocaleString()} files searched · {matches.length.toLocaleString()} found
        {#if scan.missing > matches.length}· {(scan.missing - matches.length).toLocaleString()} not found in these folders{/if}
      </span>
    {/if}
  </div>

  {#if error}<p class="banner error">{error}</p>{/if}

  {#if done}
    <div class="banner ok">
      <div>
        {#if done.undone}
          <strong>Undone.</strong> The libraries point at the old locations again.
        {:else}
          <strong>{done.count} song{done.count === 1 ? "" : "s"} pointed at the moved files.</strong>
          {#each outcomes(done) as [name, o] (name)}
            <span class="lib">{name}: {o?.switched ?? 0}{#if o?.error} — {o.error}{/if}{#if o?.skipped.length} ({o.skipped.length} skipped){/if}</span>
          {/each}
        {/if}
        {#each refused as [old, why] (old)}<div class="muted">{baseName(old)}: {why}</div>{/each}
      </div>
      {#if !done.undone}<button class="secondary compact" onclick={undo} disabled={busy}>Undo</button>{/if}
    </div>
  {/if}

  {#if scan && !matches.length}
    <p class="muted">
      {scan.missing === 0 ? "Nothing is missing: every song's file is where its library says." : "None of the missing songs were found in these folders. Add the folder they moved to and search again."}
    </p>
  {:else if matches.length}
    <div class="bar">
      <span>
        <strong>{counts.certain}</strong> sure{#if counts.probable} · <strong>{counts.probable}</strong> maybe{/if}{#if counts.ambiguous} · <strong>{counts.ambiguous}</strong> to choose{/if}
      </span>
      <button class="link" onclick={() => setAll(true, "certain")}>Tick all sure ones</button>
      <button class="link" onclick={() => setAll(false)}>Untick all</button>
    </div>
    <div class="list" style="height: {Math.min(VIEW_H, matches.length * ROW_H + 2)}px" onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
      <div style="height: {matches.length * ROW_H}px; position: relative">
        {#each visible as m, i (m.track.id)}
          <div class="row" style="top: {(first + i) * ROW_H}px; height: {ROW_H}px">
            <input
              type="checkbox"
              checked={ticked.has(m.track.id)}
              disabled={m.confidence === "ambiguous" && !pick.has(m.track.id)}
              onchange={() => toggle(m)}
              aria-label="Move {label(m)}"
            />
            <div class="what">
              <div class="name">{label(m)} <span class="badge {m.confidence}">{m.confidence === "certain" ? "sure" : m.confidence === "probable" ? "maybe" : "choose"}</span></div>
              <div class="muted path" title={m.track.location}>was {m.track.location}</div>
            </div>
            <div class="to">
              {#if m.confidence === "ambiguous"}
                <select value={pick.get(m.track.id) ?? -1} onchange={(e) => choose(m, Number(e.currentTarget.value))}>
                  <option value={-1}>{m.candidates.length} files fit: choose…</option>
                  {#each m.candidates as c, ci (c.path)}<option value={ci}>{c.path}</option>{/each}
                </select>
              {:else}
                <div class="path" title={m.candidates[0].path}>now {m.candidates[0].path}</div>
                {#if m.confidence === "probable"}
                  <div class="muted path">{m.candidates[0].same_size ? "same size, different name" : "same name, file changed (re-tagged?)"}</div>
                {/if}
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </div>
    <div class="apply">
      <button class="primary big" onclick={apply} disabled={busy || !moves.length}>
        Point {moves.length.toLocaleString()} song{moves.length === 1 ? "" : "s"} at their files
      </button>
    </div>
  {/if}
</div>

<style>
  .moved { font-size: 13px; }
  .muted { color: var(--muted); }
  .intro { margin: 0 0 12px; max-width: 760px; }
  .folders { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 12px; }
  .chip { display: inline-flex; align-items: center; gap: 6px; max-width: 360px; padding: 3px 4px 3px 10px; border: 1px solid var(--border); border-radius: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chip .x { background: none; border: none; color: var(--muted); cursor: pointer; font-size: 15px; line-height: 1; padding: 0 4px; }
  .top { display: flex; align-items: center; gap: 14px; margin-bottom: 12px; }
  .banner { padding: 8px 12px; border-radius: 6px; margin: 0 0 12px; }
  .banner.error { background: var(--danger-bg); color: var(--danger); }
  .banner.ok { display: flex; justify-content: space-between; gap: 12px; align-items: flex-start; border: 1px solid var(--border); }
  .lib { margin-left: 12px; }
  .bar { display: flex; align-items: center; gap: 14px; margin-bottom: 8px; }
  .list { overflow-y: auto; border: 1px solid var(--border); border-radius: 6px; }
  .row { position: absolute; left: 0; right: 0; display: grid; grid-template-columns: 28px minmax(0, 1fr) minmax(0, 1fr); gap: 10px; align-items: center; padding: 0 10px; border-bottom: 1px solid var(--border); box-sizing: border-box; }
  .what, .to { min-width: 0; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; direction: rtl; text-align: left; }
  .to select { width: 100%; font-size: 12px; }
  .badge { font-size: 11px; padding: 1px 6px; border-radius: 8px; margin-left: 6px; border: 1px solid var(--border); color: var(--muted); }
  .badge.certain { color: var(--accent, inherit); }
  .apply { margin-top: 12px; }
</style>
