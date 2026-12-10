<script lang="ts">
  // Tidy: Smart fixes (tab id "health"), Genre and Artist cleanup, and
  // Health file checks (tab id "files"), for one
  // library on this computer.
  import { progressOf, setActivityText, track } from "$lib/status.svelte";
  import { onDestroy, onMount } from "svelte";
  import { save } from "@tauri-apps/plugin-dialog";
  import { ask } from "$lib/dialog.svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { djApps, getSettings, librariesInStep, setSettings, type Settings, type AppId, type AppInfo, type ChangeSet, type SourceSpec } from "$lib/api";
import { appliedEntries } from "$lib/api";
import { cleanupApply, exportPendingPlaylist, pushPendingToRekordbox, stopApply, tidyPending, tidyRekordboxCloudSync, type PendingTrack, type TrackFix } from "$lib/features/tidy/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import ArtworkView from "./ArtworkView.svelte";
  import TagLookupView from "./TagLookupView.svelte";
  import FileCheck from "./FileCheck.svelte";
  import DuplicateFiles from "./DuplicateFiles.svelte";
  import HealthFixes from "./HealthFixes.svelte";
  import UsbCheck from "./UsbCheck.svelte";
  import MovedFiles from "./MovedFiles.svelte";
  import ValueCleanup from "./ValueCleanup.svelte";

  interface Props {
    /** Called after files/Engine changed, so imported libraries refresh. */
    onchanged: () => void;
    onshowbackups: () => void;
  }
  let { onchanged, onshowbackups }: Props = $props();

  type Tab = "health" | "values" | "files" | "dups" | "artwork" | "tags" | "moved" | "usb";
  let tab: Tab = $state("health");

  // Everything mirrored: no library to choose, changes go everywhere. Only
  // when both write targets are on too, so the line shown is never untrue.
  let inStep = $state(false);
  function refreshInStep() {
    librariesInStep().then((v) => (inStep = v)).catch(() => (inStep = false));
  }
  /** Which tag field the Genres & artists part cleans up. */
  let valueField: "genre" | "artist" = $state("genre");

  // Four top-level groups keep the tab row short; each group's parts are
  // switched with a second `.subnav` beside it. Everything below is keyed on
  // the part (`tab`), as before.
  const GROUPS: { id: string; label: string; tabs: [Tab, string, string][] }[] = [
    {
      id: "text",
      label: "Tags",
      tabs: [
        ["health", "Smart fixes", "Casing, promo text, broken characters"],
        ["values", "Genres & artists", "Rename, merge or remove"],
        ["tags", "Find tags online", "Fill in missing tags"],
      ],
    },
    {
      id: "files",
      label: "Files",
      tabs: [
        ["files", "Health", "Missing, broken or fake lossless files"],
        ["dups", "Duplicates", "The same file more than once"],
        ["moved", "Moved files", "Find songs that moved"],
        ["artwork", "Artwork", "Find covers, shrink big ones"],
      ],
    },
    { id: "usb", label: "USB stick", tabs: [["usb", "Check USB stick", "Problems players trip over"]] },
  ];
  function go(t: Tab) {
    tab = t;
  }

  // The tools list's width: drag its right edge (remembered on this computer).
  const WIDTH_KEY = "krate-tidy-tools-width";
  const clampWidth = (w: number) => Math.round(Math.min(360, Math.max(140, w)));
  let toolsWidth = $state(240);
  try {
    const saved = Number(localStorage.getItem(WIDTH_KEY));
    if (saved) toolsWidth = clampWidth(saved);
  } catch {
    // Storage unavailable: the default width is used.
  }
  function resize(e: PointerEvent) {
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const start = toolsWidth;
    const move = (m: PointerEvent) => (toolsWidth = clampWidth(start + m.clientX - startX));
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      try {
        localStorage.setItem(WIDTH_KEY, String(toolsWidth));
      } catch {
        // Not remembered; fine.
      }
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
  }
  let apps: AppInfo[] = $state([]);
  let app: AppId | null = $state(null);
  let path: string | null = $state(null);

  // Where changes go besides the audio files; the same switches as in
  // Settings, shown here so it's clear before applying.
  let settings = $state<Settings | null>(null);
  const writeRekordbox = $derived(settings?.write_rekordbox_db ?? true);
  const writeEngine = $derived(settings?.write_engine_db ?? true);
  const simple = $derived(inStep && writeRekordbox && writeEngine);
  async function setTarget(key: "write_rekordbox_db" | "write_engine_db", on: boolean) {
    if (!settings) return;
    settings = { ...settings, [key]: on };
    await setSettings(settings).catch((e) => (applyError = String(e)));
  }
  onMount(async () => {
    getSettings()
      .then((s) => (settings = s))
      .catch(() => {});
    refreshInStep();
    window.addEventListener("focus", onFocus);
    // Traktor is only a sync target so far: Tidy can't work on it.
    apps = (await djApps()).filter((a) => a.id !== "traktor_nml");
    app = (apps.find((a) => usable(a) === null && a.detected) ?? apps.find((a) => usable(a) === null))?.id ?? null;
  });

  // XML exports are snapshots that may be older than the files' tags, so
  // fixes based on them could bring back outdated values.
  function usable(a: AppInfo): string | null {
    if (!a.can_read) return "not supported";
    if (a.id === "rekordbox_xml") return "may be out of date";
    return null;
  }

  // Libraries on external drives (USB sticks) hold exported copies; fixing
  // them makes the stick disagree with its own export and gets overwritten
  // by the next export. Fix the computer's library, then re-export/sync.
  const onExternalDrive = $derived(path !== null && /^\/Volumes\//.test(path));

  // Every tab except USB stick: work on OpenCrate's own library (source
  // null) or a DJ app's. One remembered choice for all tabs.
  const ART_KEY = "tidy.artwork.library";
  let artLib: "own" | "app" = $state("own");
  try {
    if (localStorage.getItem(ART_KEY) === "app") artLib = "app";
  } catch {
    /* no storage: keep the default */
  }
  function setArtLib(v: "own" | "app") {
    artLib = v;
    try {
      localStorage.setItem(ART_KEY, v);
    } catch {
      /* ignore */
    }
  }
  /** OpenCrate's own library is the one being worked on. */
  const own = $derived((tab as Tab) !== "usb" && (artLib === "own" || simple));

  /** The chosen DJ app library (null = none chosen yet). */
  const dbSource: SourceSpec | null = $derived(
    app && path && !onExternalDrive ? ({ kind: app, path } as SourceSpec) : null,
  );
  /** What the backend is given: null for OpenCrate's library, else the DJ app's. */
  const source: SourceSpec | null = $derived(own ? null : dbSource);
  /** A library is chosen (OpenCrate's own, or a DJ app's), so views can run. */
  const ready = $derived(own || dbSource !== null);
  /** The DJ app in use (null for OpenCrate's library). */
  const effApp = $derived(own ? null : app);

  const applyDisabled: string | null = null;

  // Rekordbox with Cloud Library Sync passes Tidy's changes on to the
  // user's other computers: say so before applying.
  let cloudSync = $state(false);
  $effect(() => {
    const src = source;
    const isReady = ready;
    if (!isReady || !writeRekordbox) {
      cloudSync = false;
      return;
    }
    tidyRekordboxCloudSync(src)
      .then((on) => (cloudSync = on && source === src && ready === isReady))
      .catch(() => (cloudSync = false));
  });

  // Tracks whose files Tidy already changed but the library doesn't show
  // yet (Rekordbox until "Reload Tag"); scans treat them as fixed.
  let pending: PendingTrack[] = $state([]);
  async function loadPending() {
    pending = ready ? await tidyPending(source).catch(() => []) : [];
  }
  $effect(() => {
    void source;
    loadPending();
  });
  // Rekordbox may have reloaded tags meanwhile: re-check on return.
  function onFocus() {
    loadPending();
    refreshInStep();
  }
  onDestroy(() => window.removeEventListener("focus", onFocus));

  let pushing = $state(false);
  let pushNotice = $state("");
  /** Write the waiting changes straight into Rekordbox. */
  async function pushPending() {
    const s = dbSource;
    if (!s || own) return;
    pushing = true;
    applyError = "";
    pushNotice = "";
    try {
      const r = await track(`Writing ${pending.length} tracks into Rekordbox…`, pushPendingToRekordbox(s));
      if (r.error) applyError = `Rekordbox couldn't be updated: ${r.error}`;
      else pushNotice = `Rekordbox updated for ${r.tracks_updated} track${r.tracks_updated === 1 ? "" : "s"}.`;
      onchanged();
      await loadPending();
    } catch (e) {
      applyError = String(e);
    } finally {
      pushing = false;
    }
  }

  const appName = $derived(own ? "OpenCrate" : (apps.find((a) => a.id === app)?.name ?? "the library"));
  // Zero-width and direction marks are invisible; show their code instead.
  const visible = (s: string) =>
    s.replace(/[\u200b-\u200f\u202a-\u202e\u2060-\u2064\ufeff]/g, (c) => `⟨U+${c.charCodeAt(0).toString(16).toUpperCase().padStart(4, "0")}⟩`);
  let progress: { done: number; total: number } | null = $state(null);
  /** "stop" / "undo" once the user asked to stop the running apply. */
  let stopping: "stop" | "undo" | null = $state(null);
  async function stop(undo: boolean) {
    stopping = undo ? "undo" : "stop";
    await stopApply(undo).catch(() => {});
  }
  let result: ChangeSet | null = $state(null);
  let applyError = $state("");

  let unlisten: UnlistenFn | null = null;
  listen<{ done: number; total: number }>("apply-progress", (e) => {
    if (progress) {
      progress = e.payload;
      setActivityText(`Writing tags… ${e.payload.done} / ${e.payload.total} files`, progressOf(e.payload.done, e.payload.total));
    }
  }).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  /** Write the selected changes into the audio files (and Engine DJ). */
  async function apply(fixes: TrackFix[], selected: Set<string>, label: string) {
    await applyChanges(fixes, selected, label);
  }
  /** Same, but hands back the result (null if cancelled or failed), so Tag lookup can drop what was applied. */
  const applyForTags = applyChanges;
  async function applyChanges(fixes: TrackFix[], selected: Set<string>, label: string): Promise<ChangeSet | null> {
    if (!ready) return null;
    const chosen = fixes
      .map((f) => ({ ...f, changes: f.changes.filter((c) => selected.has(`${f.location}\u0000${c.field}`)) }))
      .filter((f) => f.changes.length > 0);
    const changes = chosen.reduce((n, f) => n + f.changes.length, 0);
    const ok = await ask(
      `${changes} change${changes === 1 ? "" : "s"} will be written into ${chosen.length} audio file${chosen.length === 1 ? "" : "s"}, and into ${writeRekordbox ? "Rekordbox and Engine DJ" : "Engine DJ"} for tracks they have. Each file and library is backed up first, and you can undo this from the Backups tab.${writeRekordbox ? " Rekordbox must be closed." : ""}`,
      { title: "Apply changes?", kind: "warning", okLabel: "Apply" },
    );
    if (!ok) return null;
    applyError = "";
    result = null;
    progress = { done: 0, total: chosen.length };
    stopping = null;
    try {
      result = await track(`Writing tags… 0 / ${chosen.length} files`, cleanupApply(source, chosen, label), () => void stop(false));
      onchanged();
      await loadPending();
      return result;
    } catch (e) {
      applyError = String(e);
      return null;
    } finally {
      progress = null;
      stopping = null;
    }
  }

  /** Write the pending changes into their files once more, e.g. after a
   * fix to how OpenCrate writes a format. */
  function rewritePending() {
    const all = new Set(pending.flatMap((p) => p.changes.map((c) => `${p.location}\u0000${c.field}`)));
    return apply(pending, all, "Write again for Reload Tag");
  }

  let playlistSaved = $state("");
  /** Save the waiting tracks as a playlist to import into Rekordbox, so
   * they can all be selected and reloaded at once. */
  async function savePendingPlaylist() {
    if (!ready) return;
    const dest = await save({
      title: "Save playlist for Rekordbox",
      defaultPath: "OpenCrate - Reload Tag.m3u8",
      filters: [{ name: "Playlist", extensions: ["m3u8"] }],
    });
    if (!dest) return;
    try {
      const n = await exportPendingPlaylist(source, dest);
      playlistSaved = `Saved ${n} track${n === 1 ? "" : "s"}.`;
    } catch (e) {
      applyError = String(e);
    }
  }

  function failedOf(r: ChangeSet | null) {
    return r ? r.entries.filter((e) => e.error) : [];
  }
  const failed = $derived(failedOf(result));
</script>

<div class="tidy" style:grid-template-columns="{toolsWidth}px minmax(0, 1fr)">
<nav class="tools" aria-label="Tidy tools">
  {#each GROUPS as g (g.id)}
    <h3>{g.label}</h3>
    {#each g.tabs as [id, label, hint] (id)}
      <button class:on={tab === id} onclick={() => go(id)} aria-current={tab === id ? "page" : undefined}>
        <span class="tname">{label}</span>
        <span class="thint">{hint}</span>
      </button>
    {/each}
  {/each}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="grip" title="Drag to change the width; double-click for the default" onpointerdown={resize} ondblclick={() => {
    toolsWidth = 240;
    try { localStorage.removeItem(WIDTH_KEY); } catch { /* fine */ }
  }}></div>
</nav>
<div class="cleanup">
  <header>
    {#if tab !== "usb" && tab !== "moved" && tab !== "dups" && !simple}
      <div class="artlib">
        <span class="muted">Library:</span>
        <select
          value={artLib}
          onchange={(e) => setArtLib(e.currentTarget.value as "own" | "app")}
          title="OpenCrate library: every song in OpenCrate's library, once, wherever it came from. Changes also go into the audio files and the other libraries ticked here. DJ app library: only the tracks of one Rekordbox or Engine DJ library."
        >
          <option value="own">OpenCrate library</option>
          <option value="app">DJ app library…</option>
        </select>
      </div>
    {/if}
    <div class="picker" class:hidden={tab === "usb" || tab === "moved" || tab === "dups" || own}><LibraryPicker label="Library" {apps} unavailable={usable} bind:app bind:path /></div>
    {#if simple && tab !== "usb" && tab !== "moved"}
      <p class="muted everywhere" title="Everything is kept in step (Settings → Sync → Keep everything in step), so there is no library to choose. Every change is backed up first; Rekordbox and Engine DJ must be closed.">
        {#if tab === "artwork"}
          Changes go to your audio files, OpenCrate and Engine DJ (everything is kept in step); in Rekordbox use Reload Tag.
        {:else if tab === "dups"}
          Changes go everywhere: OpenCrate, Rekordbox and Engine DJ (everything is kept in step).
        {:else}
          Changes go everywhere: your audio files, OpenCrate, Rekordbox and Engine DJ (everything is kept in step).
        {/if}
      </p>
    {/if}
    {#if tab === "dups" && settings && !simple}
      <div class="targets">
        <span class="muted" title="Removing duplicates always changes OpenCrate's library, plus the libraries ticked here.">Changes go to:</span>
        <span class="always">OpenCrate library</span>
        <label title="Keep Engine DJ's library in step (backed up first; Engine DJ must be closed).">
          <input type="checkbox" checked={writeEngine} onchange={(e) => setTarget("write_engine_db", e.currentTarget.checked)} /> Engine DJ
        </label>
        <label title="Keep Rekordbox's library in step: playlist places of the extra copy move to the copy that stays (backed up first; Rekordbox must be closed). The extra track itself stays in Rekordbox's collection for now: remove it there.">
          <input type="checkbox" checked={writeRekordbox} onchange={(e) => setTarget("write_rekordbox_db", e.currentTarget.checked)} /> Rekordbox
        </label>
      </div>
    {/if}
    {#if tab !== "usb" && tab !== "moved" && tab !== "dups" && settings && !simple}
      <div class="targets">
        <span class="muted" title="The library only decides which tracks are checked. Changes always go into the audio files, plus the libraries ticked here.">Changes go to:</span>
        <span class="always">Audio files</span>
        {#if tab === "artwork"}
          <span class="muted" title="Rekordbox's library isn't written for covers: use Reload Tag in Rekordbox afterwards.">Rekordbox: use Reload Tag</span>
        {:else}
        <label title="Write changes straight into Rekordbox's library (backed up first; Rekordbox must be closed). Off: use Reload Tag in Rekordbox.">
          <input type="checkbox" checked={writeRekordbox} onchange={(e) => setTarget("write_rekordbox_db", e.currentTarget.checked)} /> Rekordbox
        </label>
        {/if}
        <label title="Keep Engine DJ's library in step (backed up first; Engine DJ must be closed).">
          <input type="checkbox" checked={writeEngine} onchange={(e) => setTarget("write_engine_db", e.currentTarget.checked)} /> Engine DJ
        </label>
      </div>
    {/if}
    {#if tab !== "usb" && tab !== "moved" && tab !== "dups" && settings && cloudSync}
      <p class="cloud">
        This Rekordbox library uses Cloud Library Sync: changes OpenCrate writes into it go to your other computers the next
        time Rekordbox syncs.
      </p>
    {/if}
  </header>

  {#if applyError}
    <div class="status error">
      <span>{applyError}</span>
      <button class="x" onclick={() => (applyError = "")} aria-label="Dismiss">×</button>
    </div>
  {/if}
  {#if result}
    <div class="status" class:warnbg={failed.length > 0 || result.engine?.error || result.stale?.length}>
      <div>
        {#if result.undone_at}
          <strong>Stopped and undone.</strong> The {appliedEntries(result).length} file{appliedEntries(result).length === 1 ? "" : "s"} changed before you stopped {appliedEntries(result).length === 1 ? "was" : "were"} restored{result.engine?.tracks_updated ? ", and Engine DJ has its old values back" : ""}.
        {:else}
          <strong>{result.stopped ? "Stopped. " : ""}Changed {appliedEntries(result).length} file{appliedEntries(result).length === 1 ? "" : "s"}{result.stopped ? ` before you stopped` : ""}.</strong>
        {/if}
        {#if result.engine && !result.undone_at}
          {#if result.engine.error}
            Engine DJ couldn't be updated: {result.engine.error}
          {:else if result.engine.tracks_updated > 0}
            Engine DJ updated for {result.engine.tracks_updated} track{result.engine.tracks_updated === 1 ? "" : "s"}.
          {/if}
        {/if}
        {#if result.rekordbox && !result.undone_at}
          {#if result.rekordbox.error}
            Rekordbox couldn't be updated: {result.rekordbox.error} Use <em>Reload Tag</em> in Rekordbox instead.
          {:else if result.rekordbox.tracks_updated > 0}
            Rekordbox updated for {result.rekordbox.tracks_updated} track{result.rekordbox.tracks_updated === 1 ? "" : "s"}.
          {/if}
        {:else if effApp === "rekordbox_db" && !result.undone_at}
          In Rekordbox, select these tracks and choose <em>Reload Tag</em> to see the changes there.
        {/if}
        {#if result.stale?.length}
          <details open>
            <summary>
              {result.stale.length} change{result.stale.length === 1 ? " was" : "s were"} left out: changed in {appName} since the preview
            </summary>
            <ul>
              {#each result.stale as s}<li><b>{s.display}</b> — {s.field}: now “{visible(s.now)}” (preview showed “{visible(s.previewed)}”)</li>{/each}
            </ul>
          </details>
        {/if}
        {#if failed.length}
          <details>
            <summary>{failed.length} file{failed.length === 1 ? "" : "s"} couldn't be changed</summary>
            <ul>{#each failed as e}<li><b>{e.display}</b> — {e.error}</li>{/each}</ul>
          </details>
        {/if}
        <button class="link" onclick={onshowbackups}>Undo or review in Backups</button>
      </div>
      <button class="x" onclick={() => (result = null)} aria-label="Dismiss">×</button>
    </div>
  {/if}

  {#if pushNotice && pending.length === 0}
    <div class="status">
      <span>{pushNotice}</span>
      <button class="x" onclick={() => (pushNotice = "")} aria-label="Dismiss">×</button>
    </div>
  {/if}
  {#if pending.length > 0 && !result && tab !== "usb"}
    <div class="status warnbg">
      <div>
        <strong>{pending.length} track{pending.length === 1 ? " has" : "s have"} changes in {pending.length === 1 ? "its file" : "their files"} that {appName} doesn't show yet.</strong>
        {#if effApp === "rekordbox_db"}
          {#if writeRekordbox}
            OpenCrate can write them into Rekordbox now (Rekordbox must be closed). Until then, Tidy treats {pending.length === 1 ? "it" : "them"} as fixed.
            <div class="actions">
              <button class="secondary" onclick={pushPending} disabled={pushing}>{pushing ? "Writing…" : "Write into Rekordbox now"}</button>
              <button class="link" onclick={savePendingPlaylist}>or save a playlist for Reload Tag…</button>
            </div>
          {:else}
            In Rekordbox, select {pending.length === 1 ? "it" : "them"} and choose <em>Reload Tag</em>. Until then, Tidy treats {pending.length === 1 ? "it" : "them"} as fixed.
            <div class="actions">
              <button class="secondary" onclick={savePendingPlaylist}>Save as playlist for Rekordbox…</button>
              <button class="link" onclick={rewritePending}>Write files again</button>
              <span class="muted">(if Reload Tag doesn't pick them up)</span>
            </div>
          {/if}
          {#if playlistSaved}
            <p class="steps">
              {playlistSaved} In Rekordbox: <em>File › Import › Import Playlist</em>, choose that file, open the new
              playlist, select all (⌘A), right-click › <em>Reload Tag</em>. Then delete the playlist (the tracks stay).
            </p>
          {/if}
        {:else}
          Tidy treats {pending.length === 1 ? "it" : "them"} as fixed.
        {/if}
        <details>
          <summary>Show tracks</summary>
          <ul>
            {#each pending as p (p.location)}
              <li title={p.location}>
                <b>{p.display || p.location.split("/").pop()}</b>
                {#if p.playlists.length}<div class="where">in {p.playlists.join(" · ")}</div>{:else}<div class="where">not in any playlist</div>{/if}
                {#each p.changes as c (c.field)}<div class="pend">{c.field}: <s>{visible(c.before)}</s> → {visible(c.after)}</div>{/each}
              </li>
            {/each}
          </ul>
        </details>
      </div>
    </div>
  {/if}

  <div class="body" class:split={tab === "health" && ready}>
    {#if tab === "usb"}
      <UsbCheck />
    {:else if tab === "moved"}
      <MovedFiles {onchanged} />
    {:else if !own && onExternalDrive}
      <div class="banner warn">
        <strong>This library is on an external drive.</strong> USB sticks hold exported copies of your music: fixing them
        directly would make the stick disagree with its own export database, and the next export would overwrite the
        fixes anyway. Tidy the library on this computer, then re-export or sync the stick. To check
        the stick itself, use <button class="link" onclick={() => go("usb")}>USB stick</button>.
      </div>
    {:else if !ready}
      <p class="muted">Choose a library above.</p>
    {:else if tab === "health"}
      <HealthFixes {source} onapply={apply} applyLabel="Apply selected" {applyDisabled} />
    {:else if tab === "values"}
      <nav class="subnav valuefield">
        <button class:on={valueField === "genre"} onclick={() => (valueField = "genre")}>Genres</button>
        <button class:on={valueField === "artist"} onclick={() => (valueField = "artist")}>Artists</button>
      </nav>
      {#key valueField}
        <ValueCleanup {source} field={valueField} noun={valueField} onapply={apply} applyLabel="Apply" {applyDisabled} />
      {/key}
    {:else if tab === "artwork"}
      <ArtworkView {source} {onchanged} />
    {:else if tab === "tags"}
      <TagLookupView {source} {onchanged} onapply={applyForTags} />
    {:else if tab === "dups"}
      <DuplicateFiles {onchanged} engine={writeEngine} rekordbox={writeRekordbox} />
    {:else}
      <FileCheck {source} />
    {/if}
  </div>
</div>
</div>

<style>
  /* The tools list on the left (like Settings), the chosen tool on the right. */
  .tidy {
    display: grid;
    grid-template-columns: 240px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }
  .tools {
    background: var(--panel);
    border-right: 1px solid var(--border);
    padding: 10px 10px 14px;
    overflow-y: auto;
    position: relative;
  }
  /* The drag handle on the list's right edge. */
  .grip {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    width: 6px;
    cursor: col-resize;
  }
  .grip:hover {
    background: var(--accent-bg);
  }
  /* A small pull tab in the middle of the edge shows it can be dragged. */
  .grip::after {
    content: "";
    position: absolute;
    top: 50%;
    right: 1px;
    width: 4px;
    height: 32px;
    margin-top: -16px;
    border-radius: 2px;
    background: repeating-linear-gradient(to bottom, var(--muted) 0 2px, transparent 2px 5px);
    opacity: 0.6;
  }
  .grip:hover::after {
    background: var(--accent);
    opacity: 1;
  }
  .tools h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 14px 10px 6px;
  }
  .tools h3:first-child {
    margin-top: 4px;
  }
  .tools button {
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    padding: 6px 10px;
    border-radius: 3px;
    cursor: pointer;
    margin-bottom: 2px;
  }
  .tools button:hover {
    background: var(--hover);
  }
  .tools button.on {
    background: var(--accent-bg);
  }
  .tname {
    display: block;
    font-weight: 600;
  }
  .thint {
    display: block;
    color: var(--muted);
    font-size: 11px;
    margin-top: 1px;
  }
  .cleanup {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 20px;
    padding: 8px 20px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
    font-size: 13px;
  }
  .artlib {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .artlib select {
    font: inherit;
  }
  .picker {
    flex: 1 1 300px;
    min-width: 0;
    max-width: 640px;
  }
  /* LibraryPicker is shared; here its select and the path sit on one line. */
  .picker :global(.picker) {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 10px;
  }
  .picker :global(.row) {
    flex: none;
    grid-template-columns: auto 190px;
    gap: 8px;
  }
  .picker :global(.location) {
    margin: 0;
    flex: 1 1 140px;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .picker :global(.found) {
    flex: 1 1 0;
    min-width: 0;
  }
  .picker :global(.links) {
    margin: 0;
    flex: none;
    white-space: nowrap;
  }
  .picker :global(.link) {
    margin-right: 8px;
  }
  .subnav {
    flex: none;
  }
  .everywhere {
    margin: 0;
  }
  .valuefield {
    margin-bottom: 12px;
  }
  .cloud {
    flex-basis: 100%;
    margin: 0 0 4px;
    font-size: 12px;
    color: var(--warn, #e0a030);
  }
  .targets {
    flex: 0 1 auto;
    margin-left: auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    font-size: 12px;
  }
  .targets label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
  }
  .targets input {
    width: 15px;
    height: 15px;
    margin: 0;
  }
  .always::before {
    content: "✓ ";
    color: var(--ok);
  }
  .picker.hidden {
    display: none;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 20px;
  }
  /* Smart fixes manages its own two scrolling columns. */
  .body.split {
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  .body.split > :global(*) {
    flex: 1;
    min-height: 0;
  }
  .muted {
    color: var(--muted);
  }
  .status {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 20px;
    font-size: 13px;
    background: var(--ok-bg);
    border-bottom: 1px solid var(--border);
    line-height: 1.5;
  }
  .status.warnbg {
    background: var(--warn-bg);
  }
  .status.error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .status ul {
    margin: 4px 0;
    padding-left: 20px;
    max-height: 160px;
    overflow-y: auto;
  }
  .where {
    color: var(--warn-text);
    font-size: 12px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 0 2px;
  }
  .steps {
    margin: 4px 0;
  }
  .pend {
    color: var(--muted);
    font-size: 12px;
    word-break: break-word;
  }
  .status .x {
    background: none;
    border: none;
    color: inherit;
    font-size: 16px;
    cursor: pointer;
    align-self: flex-start;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    margin-left: 6px;
  }
  .banner.warn {
    background: var(--warn-bg);
    border: 1px solid var(--warn-border);
    color: var(--warn-text);
    padding: 10px 14px;
    border-radius: 4px;
    font-size: 13px;
    line-height: 1.5;
    max-width: 760px;
  }
</style>
