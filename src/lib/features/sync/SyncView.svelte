<script lang="ts">
  // Sync one DJ library into another: choose source, target and options,
  // preview exactly what will change, then sync. A verified backup of the
  // target is always taken first.
  import { isCancelled, track, trackRead } from "$lib/status.svelte";
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { djApps, getSettings, type AppId, type AppInfo, type Settings, type SourceSpec, type SyncSummary } from "$lib/api";
import { engineRunning, ownImportApply, ownImportPreview, syncApply, syncPreview, syncRekordboxApply, syncRekordboxPreview, syncRunsList, syncSourcePlaylists, syncTraktorApply, syncTraktorPreview, syncUndo, type OwnImportDone, type OwnImportLibraryPreview, type SyncRun, type CueSelection, type PlaylistOutline, type Resolution, type SyncMode, type SyncOptions, type SyncResult } from "$lib/features/sync/api";
  import type { SyncConflict, SyncSide } from "$lib/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import PlaylistPicker from "$lib/features/sync/PlaylistPicker.svelte";

  interface Props {
    onshowbackups: () => void;
    /** Called after a successful sync, so imported libraries can refresh. */
    onsynced: () => void;
  }
  let { onshowbackups, onsynced }: Props = $props();

  // ---- Choices ----
  let apps: AppInfo[] = $state([]);
  let fromApp: AppId | null = $state(null);
  let fromPath: string | null = $state(null);
  let toApp: AppId | null = $state(null);
  let toPath: string | null = $state(null);
  let scope: "full" | "playlists" = $state("full");
  let selected: string[][] = $state([]);
  let mode = $state<SyncMode>("merge");
  let cues: CueSelection = $state("hot_only");
  let keepDuplicates = $state(false);
  let overwrite = $state(false);
  let lockGrids = $state(true);
  // Traktor only: replace the track info it already has.
  let overwriteInfo = $state(false);
  /** Traktor, Rewrite: take other songs out of the collection. */
  let removeSongs = $state(false);
  // Copy changes made in Engine back into Rekordbox (Rekordbox's own
  // library only, not an XML export).
  let twoWay = $state(true);

  // Importing into OpenCrate's own library (by hand, only adds). Several
  // libraries can come in at once: every one's data is kept as versions, and
  // the user's defaults (Settings) say which songs use.
  let ownPicked: Record<string, boolean> = $state({});
  let ownChoose = $state(true);
  let ownReplace = $state(false);
  let ownInfo = $state(true);
  let ownSampler = $state(true);
  let ownPreview: OwnImportLibraryPreview[] | null = $state(null);
  let ownResult: OwnImportDone | null = $state(null);
  let settings: Settings | null = $state(null);

  // ---- State ----
  let outline: PlaylistOutline[] = $state([]);
  let outlineError = $state("");
  let preview: SyncSummary | null = $state(null);
  let result: SyncResult | null = $state(null);
  let busy = $state("");
  let error = $state("");
  let running = $state(false);

  onMount(() => void loadRuns());
  onMount(() => void getSettings().then((x) => { settings = x; cues = x.cue_types === "hot" ? "hot_only" : x.cue_types === "memory" ? "memory_only" : "both"; }).catch(() => {}));
  onMount(async () => {
    try {
      apps = await djApps();
      // Default: the first readable app that was found, synced into the
      // first writable app that isn't the same one.
      const readable = apps.filter((a) => a.can_read);
      fromApp = (readable.find((a) => a.detected && a.id !== "engine_dj") ?? readable[0])?.id ?? null;
      toApp = apps.find((a) => a.can_write && a.id !== fromApp)?.id ?? null;
      // Libraries found on this computer are ticked for an import into OpenCrate.
      ownPicked = Object.fromEntries(apps.filter((a) => ownCandidate(a) && libraryPath(a)).map((a) => [a.id, true]));
    } catch (e) {
      error = String(e);
    }
  });

  // OpenCrate's own library is a target too, in the same menu.
  const OPENCRATE: AppInfo = {
    id: "opencrate",
    name: "OpenCrate",
    can_read: true,
    can_write: true,
    detected: "OpenCrate's own library",
    pick: { kind: "folder" },
    locate_hint: "",
  };
  const toApps = $derived([...apps, OPENCRATE]);
  const toOwn = $derived(toApp === "opencrate");
  // OpenCrate's own library as the source: its songs, cues and grids go into
  // Engine DJ (Rekordbox follows with playlist changes passed on by themselves).
  const fromApps = $derived([...apps, OPENCRATE]);
  const fromOwn = $derived(fromApp === "opencrate");
  /** Libraries that can be imported into OpenCrate (Rekordbox's database, Engine DJ's). */
  const ownCandidate = (a: AppInfo) => a.can_read && a.id !== "rekordbox_xml" && a.id !== "opencrate";
  function libraryPath(a: AppInfo): string | null {
    try {
      return localStorage.getItem(`krate.library.${a.id}`) ?? a.detected;
    } catch {
      return a.detected;
    }
  }
  const ownSources: SourceSpec[] = $derived(
    apps
      .filter((a) => ownCandidate(a) && ownPicked[a.id] && libraryPath(a))
      .map((a) => ({ kind: a.id, path: libraryPath(a) }) as SourceSpec),
  );
  /** One library: its playlists can be chosen; several: everything comes in. */
  const ownSingle = $derived(ownSources.length === 1);

  // Which apps each dropdown can offer, and why not.
  const sameFamily = (a: AppId | null, b: AppId) => a !== null && a.split("_")[0] === b.split("_")[0];
  function fromUnavailable(a: AppInfo): string | null {
    if (a.id === "traktor_nml") return "import it first";
    return a.can_read ? null : "not supported yet";
  }
  function toUnavailable(a: AppInfo): string | null {
    if (a.id === "opencrate") return fromOwn ? "same as source" : null;
    if (sameFamily(fromApp, a.id)) return "same as source";
    // OpenCrate's library can be synced into Rekordbox's database (songs and playlists, merge only).
    if (a.id === "rekordbox_db") return fromOwn ? null : "syncing into it is coming later (from OpenCrate it works)";
    if (!a.can_write) return "syncing into it is coming later";
    return null;
  }

  const source: SourceSpec | null = $derived(
    fromOwn
      ? ({ kind: "rekordbox_db", path: null } as SourceSpec) // not read: `own` says OpenCrate's library
      : fromApp && fromPath
        ? ({ kind: fromApp, path: fromPath } as SourceSpec)
        : null,
  );
  const toRekordbox = $derived(toApp === "rekordbox_db");
  // Into Rekordbox the whole OpenCrate library is merged (no playlist picking yet).
  $effect(() => {
    if (toRekordbox && scope !== "full") scope = "full";
  });
  const toTraktor = $derived(toApp === "traktor_nml");
  const targetLabel = $derived(toApp === "engine_dj" || toApp === "rekordbox_db" || toTraktor ? (toPath ?? "") : "");
  // Picks for conflicts listed in the preview (cleared when the choices
  // above change; a pick refreshes the preview).
  let resolutions: Resolution[] = $state([]);
  const baseOptions = $derived({
    mode,
    cues,
    keep_duplicate_cues: keepDuplicates,
    overwrite_performance: overwrite,
    lock_beatgrids: lockGrids,
    playlists: scope === "full" ? [] : selected,
    two_way: twoWay && fromApp === "rekordbox_db",
  });
  const options: SyncOptions = $derived({ ...baseOptions, resolutions });
  const traktorOptions = $derived({
    mode,
    cues,
    overwrite_performance: overwrite,
    overwrite_info: overwriteInfo,
    playlists: baseOptions.playlists,
    remove_songs: removeSongs && mode === "rewrite" && scope === "full",
  });
  const fromName = $derived(apps.find((a) => a.id === fromApp)?.name ?? "the source");
  const toName = $derived(apps.find((a) => a.id === toApp)?.name ?? "the target");
  const groupNames: Record<string, string> = { tags: "Track info", rating: "Rating", cues: "Cues", loops: "Loops", grid: "Beatgrid" };

  // Recent syncs, for undoing the last one.
  let runs: SyncRun[] = $state([]);
  async function loadRuns() {
    try {
      runs = (await syncRunsList()).filter((r) => r.status !== "running");
    } catch {
      runs = [];
    }
  }

  function runLabel(r: SyncRun): string {
    const when = new Date(r.started_at * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
    const s = r.summary;
    const what = s
      ? [
          s.tracks_added.length && `${count(s.tracks_added.length, "track")} added`,
          s.tracks_updated.length && `${s.tracks_updated.length} updated`,
          s.tracks_removed?.length && `${s.tracks_removed.length} removed`,
          s.two_way?.copied_back.length && `${s.two_way.copied_back.length} copied back`,
          s.playlists_created.length && `${count(s.playlists_created.length, "playlist")} created`,
        ]
          .filter(Boolean)
          .join(", ")
      : "";
    return `${when} · ${r.libraries.join(" + ") || "nothing written"}${what ? ` · ${what}` : ""}`;
  }

  async function undo(r: SyncRun) {
    const ok = await ask(
      `Put ${r.libraries.join(" and ")} back exactly as they were before this sync? Changes made in ${r.libraries.join(" or ")} since then are undone too; the current state is backed up first, so this can be reversed from Backups.`,
      { title: "Undo this sync?", kind: "warning", okLabel: "Undo sync" },
    );
    if (!ok) return;
    busy = "Undoing the sync…";
    error = "";
    try {
      await track("Undoing the sync…", syncUndo(r.id));
      result = null;
      preview = null;
      onsynced();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      await loadRuns();
    }
  }

  function pick(c: SyncConflict, keep: SyncSide) {
    resolutions = [...resolutions.filter((r) => !(r.location === c.location && r.group === c.group)), { location: c.location, group: c.group, keep }];
    void runPreview();
  }
  const canPreview = $derived(
    (toOwn ? ownSources.length > 0 : source !== null && targetLabel !== "") &&
      (scope === "full" || selected.length > 0) &&
      busy === "",
  );
  /** A preview with something to write is waiting for the user's yes. */
  const syncReady = $derived.by(() => {
    if (toOwn) return ownPreview !== null;
    const p = preview as SyncSummary | null;
    if (!p) return false;
    const tw = p.two_way;
    const changes = [p.tracks_added, p.tracks_updated, p.tracks_removed, p.playlists_created, p.playlists_changed, p.playlists_removed, tw.conflicts, tw.copied_back, tw.playlists_copied_back];
    return changes.some((c) => c.length > 0) || p.artwork_missing > 0 || p.waveforms_missing > 0;
  });
  /** The leaf playlists ticked in the picker, as "Folder / Name" paths. */
  function leafPaths(tree: PlaylistOutline[], ticked: string[][]): string[] {
    const out: string[] = [];
    const walk = (nodes: PlaylistOutline[], path: string[], all: boolean) => {
      for (const n of nodes) {
        const p = [...path, n.name];
        const on = all || ticked.some((t) => t.join("\u0000") === p.join("\u0000"));
        if (n.is_folder) walk(n.children, p, on);
        else if (on) out.push(p.join(" / "));
      }
    };
    walk(tree, [], false);
    return out;
  }
  const ownOptions = $derived({
    playlists: scope === "full" || !ownSingle ? [] : leafPaths(outline, selected),
    info: ownInfo,
    sampler: ownSampler,
  });
  const ownCanChoose = $derived.by(() => {
    const x: Settings | null = settings;
    return x !== null && (x.versions_cues !== "own" || x.versions_grid !== "own");
  });
  const prefName = (p: string) => (p === "rekordbox" ? "Rekordbox's" : p === "engine" ? "Engine DJ's" : "none (OpenCrate's own)");

  // Any change to the choices invalidates the preview.
  $effect(() => {
    void [source, toPath, toApp, baseOptions, overwriteInfo, removeSongs, ownPicked, ownChoose, ownReplace, ownInfo, ownSampler];
    preview = null;
    ownPreview = null;
    ownResult = null;
    error = "";
    resolutions = [];
  });

  // Load the source's playlists when choosing playlists to sync.
  $effect(() => {
    const s = toOwn ? (ownSingle ? ownSources[0] : null) : source;
    if (scope !== "playlists" || !s) return;
    outline = [];
    outlineError = "";
    syncSourcePlaylists(s, fromOwn && !toOwn)
      .then((o) => (outline = o))
      .catch((e) => (outlineError = String(e)));
  });

  async function runPreview() {
    if (!source && !toOwn) return;
    busy = "Comparing libraries…";
    error = "";
    result = null;
    ownResult = null;
    try {
      if (toOwn) {
        ownPreview = await trackRead("Preparing the import preview…", ownImportPreview(ownSources, ownOptions));
        return;
      }
      if (!source) return;
      if (toRekordbox) {
        preview = await trackRead("Preparing sync preview…", syncRekordboxPreview(toPath, mode === "rewrite"));
        return;
      }
      if (toTraktor) {
        preview = await trackRead("Preparing sync preview…", syncTraktorPreview(source, fromOwn, toPath, traktorOptions));
        return;
      }
      preview = await trackRead("Preparing sync preview…", syncPreview(source, fromOwn, toPath, options));
      running = await engineRunning();
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
    }
  }

  /** Import into OpenCrate's own library (nothing outside OpenCrate is written). */
  async function runOwnImport() {
    if (!ownPreview) return;
    busy = "Importing…";
    error = "";
    try {
      ownResult = await track("Importing into OpenCrate…", ownImportApply(ownSources, ownOptions, ownChoose, ownReplace));
      ownPreview = null;
      onsynced();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  async function runSync() {
    if (!source || !preview) return;
    if (toRekordbox) {
      if (mode === "rewrite" && (preview.playlists_removed.length > 0 || preview.playlists_changed.some((p) => p.removed > 0))) {
        const ok = await ask(
          "Rewrite will remove playlists and playlist entries from Rekordbox that aren't in OpenCrate. Your songs stay. A backup is taken first and can be restored.",
          { title: "Remove items from Rekordbox?", kind: "warning", okLabel: "Sync and remove" },
        );
        if (!ok) return;
      }
      busy = "Backing up and syncing…";
      error = "";
      try {
        result = await track("Syncing…", syncRekordboxApply(toPath, mode === "rewrite", preview));
        preview = null;
        void loadRuns();
        onsynced();
      } catch (e) {
        error = String(e);
      } finally {
        busy = "";
      }
      return;
    }
    // (Traktor: the backend refuses while it runs.)
    running = !toTraktor && (await engineRunning());
    if (running) {
      error = "Engine DJ is open. Close it, then sync again.";
      return;
    }
    if (mode === "rewrite" && (preview.playlists_removed.length > 0 || preview.playlists_changed.some((p) => p.removed > 0))) {
      const ok = await ask(
         `Rewrite will remove playlists and playlist entries from ${toName} that aren't in the source. A backup is taken first and can be restored.`,
        { title: `Remove items from ${toName}?`, kind: "warning", okLabel: "Sync and remove" },
      );
      if (!ok) return;
    }
    if (preview.tracks_removed.length > 0) {
      const ok = await ask(
        `${count(preview.tracks_removed.length, "song")} will be removed from Traktor's collection, with their cues and grids there. Your music files stay. A backup is taken first and can be restored.`,
        { title: "Remove songs from Traktor?", kind: "warning", okLabel: "Sync and remove" },
      );
      if (!ok) return;
    }
    busy = "Backing up and syncing…";
    error = "";
    try {
      result = await track(
        "Syncing…",
        toTraktor ? syncTraktorApply(source, fromOwn, toPath, traktorOptions, preview) : syncApply(source, fromOwn, toPath, options, preview),
      );
      preview = null;
      void loadRuns();
      onsynced();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  function count(n: number, word: string) {
    return `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
  }
</script>

<div class="sync">
  <form class="options" onsubmit={(e) => (e.preventDefault(), runPreview())}>
    <h2>Sync</h2>

    {#if toOwn}
      <div class="picker">
        <div class="row"><span>From</span><span class="muted">Tick the libraries to import</span></div>
        {#each apps.filter(ownCandidate) as a (a.id)}
          {@const where = libraryPath(a)}
          <label class="check" title={where ?? ""}>
            <input type="checkbox" bind:checked={ownPicked[a.id]} disabled={!where} />
            {a.name}{where ? "" : " (not found)"}
          </label>
        {/each}
        {#if ownSources.length > 1}
          <p class="hint">With more than one library, each one comes in whole. Each library's cues and grids are saved, so you can switch between them later.</p>
        {/if}
      </div>
    {:else}
      <LibraryPicker label="From" apps={fromApps} unavailable={fromUnavailable} bind:app={fromApp} bind:path={fromPath} />
    {/if}
    <LibraryPicker label="To" apps={toApps} unavailable={toUnavailable} bind:app={toApp} bind:path={toPath} />
    {#if apps.length && fromApp && !apps.some((a) => toUnavailable(a) === null)}
      <p class="hint warn">Syncing from {apps.find((a) => a.id === fromApp)?.name} into another app is coming later.</p>
    {/if}

    <div class="row">
      <span>What</span>
      <div class="subnav">
        <button type="button" class:on={scope === "full"} onclick={() => (scope = "full")}>Full library</button>
        <button type="button" class:on={scope === "playlists"} disabled={(toOwn && !ownSingle) || toRekordbox} onclick={() => (scope = "playlists")}>Playlists</button>
      </div>
    </div>
    {#if scope === "playlists" && !(toOwn && !ownSingle)}
      <div class="picker">
        {#if outlineError}
          <p class="error">{outlineError}</p>
        {:else if outline.length === 0}
          <p class="muted">Loading playlists…</p>
        {:else}
          <PlaylistPicker nodes={outline} bind:selected />
        {/if}
      </div>
    {/if}

    {#if toOwn}
      <h3>Songs and playlists</h3>
      <p class="hint">
        Missing songs and playlists are added to OpenCrate. Your music files stay where they are (nothing is copied or moved), nothing in
        OpenCrate is removed, and the libraries you pick are only read.
      </p>
      <h3>Cues, loops and beatgrids</h3>
      <p class="hint">OpenCrate always keeps every library's cues, loops and beatgrid for each song, so you can switch between them later. Which one does a song play with?</p>
      <label class="check">
        <input type="radio" name="own-choose" checked={ownChoose} onchange={() => (ownChoose = true)} disabled={!ownCanChoose} />
        <span>
          The ones I prefer in Settings
          {#if settings}
            <span class="muted">
              (cues: {prefName(settings.versions_cues)} · grid: {prefName(settings.versions_grid)})
            </span>
          {/if}
        </span>
      </label>
      <label class="check">
        <input type="radio" name="own-choose" checked={!ownChoose} onchange={() => (ownChoose = false)} />
        <span>Don't pick any: songs use OpenCrate's own until I choose</span>
      </label>
      <label class="check sub">
        <input type="checkbox" bind:checked={ownReplace} disabled={!ownChoose} />
        <span>Also change songs that already have a pick (otherwise they keep it)</span>
      </label>
      <p class="hint">Songs you edited in OpenCrate's player always keep their edits. Preferences: Settings → General → Cues, grids and track info.</p>
      <h3>Other details</h3>
      <label class="check">
        <input type="checkbox" bind:checked={ownInfo} />
        <span>Fill in blank tempo, key and ratings <span class="muted">(only empty ones; nothing is overwritten)</span></span>
      </label>
      {#if apps.some((a) => a.id === "rekordbox_db" && ownPicked[a.id])}
        <label class="check">
          <input type="checkbox" bind:checked={ownSampler} />
          <span>Also import Rekordbox's built-in sampler sounds</span>
        </label>
      {/if}
    {:else}
    <div class="row">
      <span>Mode</span>
      <div class="subnav">
        <button type="button" class:on={mode === "merge"} onclick={() => (mode = "merge")}>Merge</button>
        <button type="button" class:on={mode === "rewrite"} onclick={() => (mode = "rewrite")}>Rewrite</button>
      </div>
    </div>
    <p class="hint">
      {#if mode === "merge"}
        Adds what's missing. Never removes anything from {toName}.
      {:else}
        <strong class="warn">Makes {toName}'s playlists match the source:</strong> playlists and entries not in the
        source are removed.{#if toTraktor}{" "}Songs stay in the collection unless you tick the box below. Traktor's smart lists and its own lists stay.{/if}
      {/if}
    </p>
    {#if toTraktor && mode === "rewrite"}
      <label class="check">
        <input type="checkbox" bind:checked={removeSongs} disabled={scope !== "full"} />
        Also remove songs the source doesn't have
      </label>
      <p class="hint">
        {#if scope === "full"}
          They leave Traktor's collection, with their cues and grids there. Music files are never deleted. Songs in Traktor's
          loops, recordings and Preparation lists stay.
        {:else}
          Only when syncing the full library.
        {/if}
      </p>
    {/if}
    {#if fromApp === "rekordbox_db" && !toTraktor}
      <label class="check">
        <input type="checkbox" bind:checked={twoWay} />
        Two-way: also copy changes made in {toName} back into {fromName}
      </label>
      <p class="hint">
        Track info, ratings, hot cues, beatgrids and playlists changed in {toName} since the last sync go back into
        {fromName} (backed up first; {fromName} must be closed). Loops only go one way for now.
      </p>
    {/if}

    <h3>Cues & beatgrids</h3>
    <label class="row">
      <span>Cues</span>
      <select bind:value={cues}>
        <option value="hot_only">Hot cues only</option>
        <option value="memory_only">Memory cues only</option>
        <option value="both">Hot and memory cues</option>
      </select>
    </label>
    {#if toTraktor}
      <p class="hint">Memory cues become Traktor cues without a pad. Tracks Traktor has get only what they lack.</p>
      <label class="check">
        <input type="checkbox" bind:checked={overwrite} />
        Overwrite cues & beatgrids on tracks Traktor already has
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={overwriteInfo} />
        Overwrite track info & ratings on tracks Traktor already has
      </label>
      <p class="hint">Fade-in, fade-out and load markers, and locked beatgrids, are never changed.</p>
    {:else}
      <p class="hint">Engine DJ has no memory cues; they're placed in free hot cue slots.</p>
      <label class="check">
        <input type="checkbox" bind:checked={overwrite} />
        Overwrite cues & beatgrids on tracks Engine already has
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={keepDuplicates} />
        Keep duplicate cues (same position as an existing cue)
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={lockGrids} />
        Lock beatgrids so Engine doesn't re-analyse them
      </label>
    {/if}

    {/if}

    <div class="actions">
      {#if syncReady}
        <!-- `detail`: the second click of a double-click on Preview must not sync. -->
        <button type="button" class="primary confirm" onclick={(e) => e.detail < 2 && (toOwn ? runOwnImport() : runSync())} disabled={busy !== ""}>
          {busy || (toOwn ? "Import into OpenCrate" : "Sync now")}
        </button>
      {:else}
        <button type="submit" class="primary" disabled={!canPreview}>{busy || "Preview changes"}</button>
      {/if}
    </div>
    {#if syncReady}
      <p class="hint"><b>Nothing is written yet.</b> Check the preview, then press the button above to go ahead.</p>
    {/if}
    {#if toOwn}
      <p class="hint">Only OpenCrate's own library changes; nothing in {fromName} is written.</p>
    {:else}
      <p class="hint">A verified backup of {toName}'s library is always made before syncing. {toTraktor ? "Close Traktor first." : ""}</p>
    {/if}
  </form>

  <section class="results">
    {#if error}
      <p class="banner error">{error}</p>
    {/if}

    {#if ownResult}
      {@const r = ownResult}
      <div class="done">
        <h2>Imported into OpenCrate</h2>
        {#each r.libraries as l (l.name)}
          <h3>{l.name}</h3>
          <ul class="stats">
            <li><b>{l.imported.added}</b> new songs added{l.imported.missing_files ? ` (${l.imported.missing_files} left out: file not found)` : ""}</li>
            <li><b>{l.imported.playlists_created}</b> playlists created, <b>{l.imported.playlist_entries}</b> playlist entries added</li>
            <li><b>{l.imported.versions}</b> sets of cues, grids and info saved for switching later</li>
            {#if ownInfo}<li><b>{l.imported.filled}</b> songs got a blank tempo, key, rating or preview filled in</li>{/if}
          </ul>
        {/each}
        {#if ownChoose}<p class="hint"><b>{r.chosen}</b> songs now play with the cues or grid your Settings prefer.</p>{/if}
        <p class="hint">Right-click a song (or a selection) → Cues &amp; grid versions… to switch.</p>
      </div>
    {:else if ownPreview}
      <h2>Preview · into OpenCrate</h2>
      {#each ownPreview as l (l.name)}
        {@const o = l.preview}
        <h3>{l.name}</h3>
        <ul class="stats">
          <li><b>{o.songs}</b> songs: <b>{o.already}</b> already in OpenCrate, <b>{o.new}</b> new (added where their files are)</li>
          <li><b>{o.plan.playlists.filter((p) => !p.exists).length}</b> new playlists, <b>{o.plan.playlists.reduce((n, p) => n + p.added, 0)}</b> playlist entries to add</li>
          <li>Found in this library: <b>{o.with_cues}</b> songs with cues or loops, <b>{o.with_grid}</b> with a beatgrid, <b>{o.with_info}</b> with a tempo, key or rating</li>
          {#if o.sampler_files}<li>{o.sampler_files} Rekordbox sampler sounds {ownSampler ? "will be imported" : "are skipped"}</li>{/if}
        </ul>
        {#if o.missing_files.length}
          <details>
            <summary class="warn">{o.missing_files.length} new songs have no file and are left out</summary>
            <ul>{#each o.missing_files as m}<li>{m}</li>{/each}</ul>
          </details>
        {/if}
      {/each}
      <p class="hint">Only adds. Nothing is removed from OpenCrate, and the libraries you picked aren't changed.</p>
    {:else if result}
      <div class="done">
        <h2>Sync complete</h2>
        {@render summaryView(result.summary)}
        <p class="hint">
          Backup saved before syncing: <code>{result.backup_dir}</code>
          <button class="link" onclick={onshowbackups}>View backups</button>
        </p>
        {#if runs[0]?.undoable}
          <div class="actions">
            <button class="secondary" onclick={() => undo(runs[0])} disabled={busy !== ""}>Undo this sync</button>
          </div>
        {/if}
      </div>
    {:else if preview}
      <h2>Preview</h2>
      {#if running}
        <p class="banner error">Engine DJ is open. Close it before syncing.</p>
      {/if}
      {#if !syncReady}
        <p class="muted">Everything is already in sync. Nothing to do.</p>
      {:else}
        {@render summaryView(preview)}
      {/if}
    {:else}
      <div class="empty">
        <p>Choose what to sync, then preview the changes.</p>
        <p class="muted">Nothing is written until you press “Sync now”.</p>
      </div>
      {#if runs.length}
        <h3>Recent syncs</h3>
        <ul class="runs">
          {#each runs as r (r.id)}
            <li>
              <span class:muted={r.status !== "done"}>{runLabel(r)}{r.status === "undone" ? " · undone" : r.status === "failed" ? " · failed" : ""}</span>
              {#if r.undoable}<button class="link" onclick={() => undo(r)} disabled={busy !== ""}>Undo this sync</button>{/if}
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
  </section>
</div>

{#snippet summaryView(s: SyncSummary)}
  <ul class="stats">
    <li><b>{s.tracks_added.length}</b> tracks added</li>
    <li><b>{s.tracks_updated.length}</b> tracks updated</li>
    {#if s.tracks_removed?.length}<li class="warn"><b>{s.tracks_removed.length}</b> songs removed</li>{/if}
    {#if s.artwork_missing}<li><b>{s.artwork_missing}</b> tracks get their album art (they had none in Engine DJ)</li>{/if}
    {#if s.waveforms_missing}<li><b>{s.waveforms_missing}</b> tracks get their waveform (so Engine DJ doesn't analyse them again)</li>{/if}
    <li><b>{s.playlists_created.length}</b> playlists created</li>
    <li><b>{s.playlists_changed.length}</b> playlists changed</li>
    {#if s.playlists_removed.length}<li class="warn"><b>{s.playlists_removed.length}</b> playlists removed</li>{/if}
    {#if s.skipped.length}<li><b>{s.skipped.length}</b> tracks skipped</li>{/if}
  </ul>
  {@const tw = s.two_way}
  {#if tw.source_changes || tw.target_changes_kept || tw.removals_not_passed_on || tw.settled_by_rule}
    <p class="hint">
      Since the last sync:
      {#if tw.source_changes}{count(tw.source_changes, "change")} made in {fromName} will be copied.{/if}
      {#if tw.target_changes_kept}{count(tw.target_changes_kept, "change")} made in {toName} {tw.target_changes_kept === 1 ? "stays" : "stay"} as {tw.target_changes_kept === 1 ? "it is" : "they are"} (syncing them back to {fromName} is coming later).{/if}
      {#if tw.removals_not_passed_on}{count(tw.removals_not_passed_on, "track")} had cues or loops removed in {fromName}; they stay in {toName} (only automatic sync passes removals on).{/if}
      {#if tw.settled_by_rule}{count(tw.settled_by_rule, "conflict")} settled by your rules in Settings → Sync.{/if}
    </p>
  {/if}
  {#if tw.copied_back.length + tw.playlists_copied_back.length}
    <details open>
      <summary>Copied back into {fromName} ({tw.copied_back.length + tw.playlists_copied_back.length})</summary>
      <p class="hint">Changed in {toName} since the last sync. {fromName} must be closed.</p>
      <ul>
        {#each tw.copied_back as c}<li>{c}</li>{/each}
        {#each tw.playlists_copied_back as p}<li>Playlist {p}</li>{/each}
      </ul>
      {#if tw.playlist_tracks_not_in_source}
        <p class="hint">
          {count(tw.playlist_tracks_not_in_source, "track")} in those playlists {tw.playlist_tracks_not_in_source === 1 ? "isn't" : "aren't"}
          in {fromName}'s collection, so {tw.playlist_tracks_not_in_source === 1 ? "it's" : "they're"} left out (adding tracks to
          {fromName} is coming later).
        </p>
      {/if}
    </details>
  {/if}
  {#if tw.playlists_kept.length}
    <p class="hint">
      Changed in both libraries, so {fromName}'s version stays: {tw.playlists_kept.join(", ")}.
    </p>
  {/if}
  {#if tw.conflicts.length}
    <details open>
      <summary class="warn">Changed in both libraries ({tw.conflicts.length})</summary>
      <p class="hint">
        Pick what happens in {toName}. This sync only writes into {toName}: {fromName} stays as it is either way
        (syncing back to {fromName} is coming later). Undecided ones aren't written, and come up again next time.
      </p>
      <ul class="conflicts">
        {#each tw.conflicts as c (c.location + c.group)}
          <li>
            <div><b>{c.title}</b> <span class="muted">· {groupNames[c.group]}</span></div>
            <label class="choice"><input type="radio" name={c.location + c.group} checked={c.choice === "source"} onchange={() => pick(c, "source")} disabled={busy !== ""} /> Copy {fromName}'s: {c.source}</label>
            <label class="choice"><input type="radio" name={c.location + c.group} checked={c.choice === "target"} onchange={() => pick(c, "target")} disabled={busy !== ""} /> Leave {toName}'s: {c.target}</label>
          </li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if tw.probably_moved.length}
    <details>
      <summary>Probably the same track, moved ({tw.probably_moved.length})</summary>
      <p class="hint">Same size, length, artist and title as a track OpenCrate knows from elsewhere. They aren't linked; confirming links comes in a later version.</p>
      <ul>{#each tw.probably_moved as m}<li>{m.location} <span class="muted">— like {m.known_location}</span></li>{/each}</ul>
    </details>
  {/if}
  {#if s.mp3_offsets_estimated}
    <p class="hint">
      {count(s.mp3_offsets_estimated, "MP3")}: cue and grid timing converted with OpenCrate's MP3 offset rule{toTraktor
        ? " for Traktor."
        : " (matches Engine for ~98% of files)."}
    </p>
  {/if}
  {#if s.tracks_removed?.length}
    <details open>
      <summary class="warn">Songs removed from the collection ({s.tracks_removed.length})</summary>
      <ul>{#each s.tracks_removed as t}<li>{t}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.playlists_removed.length}
    <details open>
      <summary class="warn">Playlists removed ({s.playlists_removed.length})</summary>
      <ul>{#each s.playlists_removed as p}<li>{p}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.playlists_created.length}
    <details>
      <summary>Playlists created ({s.playlists_created.length})</summary>
      <ul>{#each s.playlists_created as p}<li>{p}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.playlists_changed.length}
    <details>
      <summary>Playlists changed ({s.playlists_changed.length})</summary>
      <ul>
        {#each s.playlists_changed as p}
          <li>{p.path} <span class="muted">+{p.added}{p.removed ? ` −${p.removed}` : ""}</span></li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if s.tracks_added.length}
    <details>
      <summary>Tracks added ({s.tracks_added.length})</summary>
      <ul>{#each s.tracks_added as t}<li>{t}</li>{/each}</ul>
    </details>
  {/if}
  {#if s.tracks_updated.length}
    <details>
      <summary>Tracks updated ({s.tracks_updated.length})</summary>
      <ul>
        {#each s.tracks_updated as t}
          <li>
            {t.title}
            <span class="muted">
              {t.tags ? "info " : ""}{t.rating ? "rating " : ""}{t.cues_replaced ? "cues updated " : t.cues_added ? `+${t.cues_added} cues ` : ""}{t.loops_added ? `+${t.loops_added} loops ` : ""}{t.beatgrid !== "unchanged" ? `grid ${t.beatgrid}` : ""}
            </span>
          </li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if s.skipped.length}
    <details>
      <summary>Skipped ({s.skipped.length})</summary>
      <ul>{#each s.skipped as t}<li>{t.title} <span class="muted">— {t.reason}</span></li>{/each}</ul>
    </details>
  {/if}
{/snippet}

<style>
  .check.sub {
    margin-left: 22px;
  }
  .runs {
    list-style: none;
    padding: 0;
  }
  .runs li {
    margin: 0 0 6px;
  }
  .conflicts {
    list-style: none;
    padding: 0;
  }
  .conflicts li {
    margin: 0 0 10px;
  }
  .choice {
    display: block;
    margin-left: 12px;
  }
  .sync {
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
    margin: 0 0 14px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 20px 0 10px;
  }
  .row {
    display: grid;
    grid-template-columns: 56px 1fr;
    align-items: center;
    gap: 10px;
    margin-bottom: 10px;
  }
  .row > span:first-child {
    color: var(--muted);
  }
  select {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 6px 8px;
    font: inherit;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    margin-right: 10px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: left;
  }
  .picker {
    margin: 0 0 12px 66px;
    max-height: 260px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 6px;
    background: var(--bg);
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin-bottom: 8px;
    cursor: pointer;
  }
  .hint {
    color: var(--muted);
    font-size: 12px;
    margin: 0 0 10px;
  }
  .warn {
    color: var(--warn);
  }
  .actions {
    margin: 18px 0 10px;
  }
  /* The same width whatever the button says. */
  .actions button.primary {
    min-width: 190px;
  }
  .results {
    padding: 16px 24px;
    overflow-y: auto;
    font-size: 13px;
  }
  .empty {
    margin-top: 80px;
    text-align: center;
  }
  .muted {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
  .banner {
    padding: 8px 12px;
    border-radius: 3px;
    background: var(--danger-bg);
  }
  .stats {
    list-style: none;
    padding: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    margin: 0 0 14px;
  }
  .stats b {
    font-size: 18px;
    margin-right: 4px;
  }
  details {
    margin-bottom: 8px;
  }
  summary {
    cursor: pointer;
    padding: 4px 0;
  }
  details ul {
    margin: 4px 0 8px;
    padding-left: 22px;
    max-height: 240px;
    overflow-y: auto;
  }
  code {
    font-size: 11px;
  }
</style>
