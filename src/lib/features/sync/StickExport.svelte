<script lang="ts">
  // Sync → USB stick, both ways and only ever by hand:
  // - Export: playlists from Rekordbox's library on this computer to a
  //   stick, for Rekordbox (Pioneer players, both formats) and/or Engine DJ
  //   (Denon players), with the music.
  // - Import: a stick's playlists into a library on this computer, matched
  //   to the computer's own files (only adds; nothing is copied).
  // Laid out like Engine DJ's export: playlists left, drives right,
  // selection and actions along the bottom.
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { djApps, editPlaylists, listSources, type Source, type SourceSpec } from "$lib/api";
  import { flash, isCancelled, progressOf, setActivityText, track, trackRead } from "$lib/status.svelte";
  import PlaylistPicker from "./PlaylistPicker.svelte";
  import {
    stickContents,
    stickDrives,
    stickEject,
    stickExportApply,
    stickEngineProfiles,
    stickExportPreview,
    ownPlaylistOutline,
    stickPendingAnalysis,
    stickWaitForAnalysis,
    stickWaitGet,
    type PendingAnalysis,
    stickImportOverview,
    stickImportPreview,
    stickImportVersions,
    syncSourcePlaylists,
    type ImportOverview,
    type ImportPlan,
    type VersionsKept,
    type Drive,
    type PlaylistOutline,
    type StickContents,
    type StickFormat,
    type StickOutcome,
    type StickPreview,
    type StickProgress,
  } from "./api";

  let source: SourceSpec | null = $state(null);
  /** Where the export comes from: OpenCrate's own library, or Rekordbox's. */
  let from: "opencrate" | "rekordbox" = $state("opencrate");
  let rekordboxFound = $state(false);
  /** Songs of the chosen playlists OpenCrate hasn't analysed yet (exports from OpenCrate). */
  let pending: PendingAnalysis | null = $state(null);
  /** Settings → Sync: an export waits for those songs to be analysed. */
  let waitForAnalysis = $state(true);
  let drives: Drive[] = $state([]);
  let stick = $state("");
  let contents: StickContents | null = $state(null);
  let outline: PlaylistOutline[] = $state([]);
  let selected: string[][] = $state([]);
  let toRekordbox = $state(true);
  let toEngine = $state(false);
  /** Engine DJ's player profiles on this computer, and the one to put on the stick ("": the stick keeps its own). */
  let profiles: string[] = $state([]);
  let profile = $state("");
  let preview: StickPreview | null = $state(null);
  // The user's say-so for songs that would leave the stick's playlists (not
  // in the library any more); asked again with every preview.
  let removeStickOnly = $state(false);
  const needsSayso = $derived.by(() => {
    const at_risk: number = preview?.rekordbox?.stick_only_songs.length ?? 0;
    return at_risk > 0 && !removeStickOnly;
  });
  let result: StickOutcome | null = $state(null);
  let busy = $state("");
  let error = $state("");
  let progress: StickProgress | null = $state(null);
  /** Recent (time, bytes) samples for the transfer speed, and the part's start. */
  let samples: [number, number][] = [];
  let started = 0;
  let speed = $state(0);
  let unlisten: UnlistenFn | undefined;

  const drive = $derived(drives.find((d) => d.root === stick));

  // ---- Import from the stick ----
  let direction: "export" | "import" = $state("export");
  /** The stick's libraries that are ticked for the import (all of them to begin with). */
  let formats: StickFormat[] = $state([]);
  let overview: ImportOverview | null = $state(null);
  const SHORT_NAMES: Record<StickFormat, string> = { rekordbox: "OneLibrary", rekordbox_legacy: "Device Library", engine: "Engine DJ" };
  const FORMAT_NAMES: Record<StickFormat, string> = {
    rekordbox: "Rekordbox OneLibrary",
    rekordbox_legacy: "Rekordbox Device Library",
    engine: "Engine DJ",
  };
  /** The libraries the stick has, in the order Rekordbox lists them. */
  const formatsOf = (d: typeof drive): StickFormat[] =>
    d ? ([d.onelibrary && "rekordbox", d.legacy && "rekordbox_legacy", d.engine && "engine"].filter(Boolean) as StickFormat[]) : [];
  let stickOutline: PlaylistOutline[] = $state([]);
  let stickSelected: string[][] = $state([]);
  let targets: Source[] = $state([]);
  let target: number | null = $state(null);
  let importPlan: ImportPlan | null = $state(null);
  let imported: { copied: number; saved_in: string[]; skipped: string[]; playlists: number; tracks: number; versions: VersionsKept | null; onlyVersions?: boolean } | null = $state(null);
  /** Which libraries have each playlist, shown next to it. */
  const badges = $derived.by(() => {
    const out = new Map<string, string[]>();
    const o: ImportOverview | null = overview;
    // Only playlists some libraries lack are labelled.
    for (const b of o?.badges ?? []) {
      if (b.formats.length !== o?.libraries.length) out.set(b.path.join("\u0000"), b.formats.map((f) => SHORT_NAMES[f]));
    }
    return out;
  });

  // Tick all of a stick's libraries when it is picked, then read them joined.
  let ticked = "";
  $effect(() => {
    if (direction !== "import" || !drive) return;
    if (ticked !== drive.root) {
      ticked = drive.root;
      formats = formatsOf(drive);
    }
  });
  $effect(() => {
    if (direction !== "import" || !drive) return;
    const [root, fs] = [drive.root, formats.filter((f) => formatsOf(drive).includes(f))];
    stickOutline = [];
    stickSelected = [];
    overview = null;
    if (!fs.length) return;
    stickImportOverview(root, fs)
      .then((o) => {
        if (stick !== root || fs.join() !== formats.join()) return;
        overview = o;
        stickOutline = o.outline;
      })
      .catch((e) => (error = String(e)));
  });
  $effect(() => {
    if (direction !== "import" || targets.length) return;
    listSources()
      .then((all) => {
        targets = all.filter((s) => s.kind === "opencrate" || s.kind === "rekordbox_db" || s.kind === "engine_dj");
        target ??= targets[0]?.id ?? null;
      })
      .catch(() => {});
  });
  const toImport = $derived(paths(stickOutline, stickSelected).paths);
  $effect(() => {
    void [stick, formats, target, toImport, direction];
    importPlan = null;
  });

  async function runImportPreview() {
    if (!stick || target === null || !toImport.length) return;
    busy = "Checking…";
    error = "";
    imported = null;
    try {
      importPlan = await trackRead("Matching the stick's tracks…", stickImportPreview(stick, formats, target, toImport));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
    }
  }

  /** Keep the libraries' cues, grids and info for the songs OpenCrate has, and apply the defaults; nothing else is imported. */
  async function runVersionsOnly() {
    busy = "Updating…";
    error = "";
    imported = null;
    try {
      const versions = await track("Keeping the cues and grids of every library…", stickImportVersions(stick, formats, toImport, true));
      imported = { copied: 0, saved_in: [], skipped: [], playlists: 0, tracks: 0, versions, onlyVersions: true };
      importPlan = null;
      window.dispatchEvent(new Event("krate:libraries-changed"));
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  async function runImport() {
    if (!importPlan || target === null) return;
    const plan = importPlan;
    busy = "Importing…";
    error = "";
    try {
      const saved = plan.edits.length
        ? await track("Importing playlists…", editPlaylists(target, plan.edits))
        : { copied: 0, saved_in: [], skipped: [] };
      // Into OpenCrate: keep every library's cues, grids and info for its songs.
      const into = targets.find((t) => t.id === target);
      const versions =
        into?.kind === "opencrate"
          ? await track("Keeping the cues and grids of every library…", stickImportVersions(stick, formats, toImport, false))
          : null;
      imported = {
        ...saved,
        playlists: plan.playlists.filter((p) => !p.exists).length,
        tracks: plan.playlists.reduce((n, p) => n + p.added, 0),
        versions,
      };
      importPlan = null;
      window.dispatchEvent(new Event("krate:libraries-changed"));
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }
  const targetName = $derived(targets.find((t) => t.id === target)?.name ?? "the library");

  async function loadDrives() {
    drives = await stickDrives().catch(() => []);
    if (!drives.some((d) => d.root === stick)) stick = drives.find((d) => d.rekordbox || d.engine)?.root ?? drives[0]?.root ?? "";
  }

  onMount(async () => {
    unlisten = await listen<StickProgress>("stick-progress", (e) => onProgress(e.payload));
    const rb = (await djApps().catch(() => [])).find((a) => a.id === "rekordbox_db" && a.detected);
    if (rb) {
      source = { kind: "rekordbox_db", path: rb.detected };
      rekordboxFound = true;
    }
    waitForAnalysis = await stickWaitGet().catch(() => true);
    profiles = await stickEngineProfiles().catch(() => []);
    await loadDrives();
    await loadOutline();
  });
  async function loadOutline() {
    outline = [];
    selected = [];
    preview = null;
    error = "";
    const fail = (e: unknown) => ((error = String(e)), []);
    if (from === "opencrate") outline = await ownPlaylistOutline().catch(fail);
    else if (source) outline = await syncSourcePlaylists(source, false).catch(fail);
    else error = "No Rekordbox library found on this computer.";
  }
  // A drive plugged in or out (OpenCrate's drive watcher): list them again.
  let unlistenDrives: UnlistenFn | undefined;
  onMount(async () => {
    unlistenDrives = await listen("drives-changed", () => void loadDrives());
  });
  onDestroy(() => (unlisten?.(), unlistenDrives?.()));

  // What's on the chosen stick now.
  $effect(() => {
    const root = stick;
    contents = null;
    if (root) stickContents(root).then((c) => stick === root && (contents = c)).catch(() => {});
  });
  // Engine DJ needs a library on the stick already.
  $effect(() => {
  });

  /** The ticked playlists of a tree (paths "Folder / Name") and their size. */
  function paths(tree: PlaylistOutline[], ticked: string[][]) {
    const out: string[] = [];
    let bytes = 0;
    const walk = (nodes: PlaylistOutline[], path: string[], all: boolean) => {
      for (const n of nodes) {
        const p = [...path, n.name];
        const on = all || ticked.some((s) => s.join("\u0000") === p.join("\u0000"));
        if (n.is_folder) walk(n.children, p, on);
        else if (on) {
          out.push(p.join(" / "));
          bytes += n.bytes;
        }
      }
    };
    walk(tree, [], false);
    return { paths: out, bytes };
  }
  const chosen = $derived(paths(outline, selected));

  /** Every top-level item ticked (a ticked folder covers what's inside). */
  const allOf = (tree: PlaylistOutline[]) => tree.map((n) => [n.name]);
  const isAll = (tree: PlaylistOutline[], ticked: string[][]) =>
    tree.length > 0 && tree.every((n) => ticked.some((t) => t.length === 1 && t[0] === n.name));

  // Changing what to export invalidates the preview.
  $effect(() => {
    void [stick, chosen, toRekordbox, toEngine];
    preview = null;
  });

  function onProgress(p: StickProgress) {
    const now = performance.now();
    if (!progress || progress.part !== p.part) {
      samples = [];
      started = now;
    }
    samples.push([now, p.bytes]);
    // Speed over the last 5 seconds.
    while (samples.length > 2 && now - samples[0][0] > 5000) samples.shift();
    const [t0, b0] = samples[0];
    speed = now - t0 > 500 ? ((p.bytes - b0) / (now - t0)) * 1000 : speed;
    progress = p;
    setActivityText(`Exporting to the stick… ${partName(p)} · ${p.done} / ${p.total}`, progressOf(p.done, p.total));
  }

  /** What an export part is called in the progress ("Engine DJ · waveform"). */
  const partName = (p: StickProgress) => (p.part === "waveform" ? "Engine DJ waveforms" : p.part === "engine" ? "Engine DJ" : "Rekordbox");

  /** Time left from the pace so far, e.g. "~3 min left". */
  const eta = $derived.by(() => {
    if (!progress || progress.done < 3) return "";
    const per = (performance.now() - started) / progress.done;
    const s = (per * (progress.total - progress.done)) / 1000;
    return s < 60 ? "<1 min left" : `~${Math.round(s / 60)} min left`;
  });

  const mb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(2)} GB` : `${(b / 1e6).toFixed(0)} MB`);

  const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(b / 1e6))} MB`);
  const fits = $derived(!drive?.free_bytes || chosen.bytes <= drive.free_bytes);

  async function runPreview() {
    if (!source && from === "rekordbox") return;
    if (!stick || !chosen.paths.length) return;
    busy = "Checking the stick…";
    error = "";
    result = null;
    try {
      removeStickOnly = false;
      preview = await trackRead("Preparing the stick export…", stickExportPreview(source ?? { kind: "rekordbox_db", path: null }, from === "opencrate", stick, chosen.paths, toRekordbox, toEngine));
      pending = from === "opencrate" ? await stickPendingAnalysis(chosen.paths) : null;
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
    }
  }

  /** Analyse the waiting songs, then preview again. True when nothing changed in the preview. */
  async function analyseFirst(): Promise<boolean> {
    if (!pending?.ids.length) return true;
    const before = JSON.stringify(preview);
    busy = "Analysing…";
    const unlistenWait = await listen<{ left: number; total: number }>("stick-analysis", (e) => {
      busy = `Analysing ${e.payload.total - e.payload.left} / ${e.payload.total}…`;
    });
    try {
      await stickWaitForAnalysis(pending.ids);
      removeStickOnly = false;
      preview = await track("Preparing the stick export…", stickExportPreview(source ?? { kind: "rekordbox_db", path: null }, true, stick, chosen.paths, toRekordbox, toEngine));
      pending = await stickPendingAnalysis(chosen.paths);
    } finally {
      unlistenWait();
    }
    return JSON.stringify(preview) === before;
  }

  async function runAnalyse() {
    error = "";
    try {
      await analyseFirst();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  async function runExport() {
    if ((!source && from === "rekordbox") || !preview) return;
    if (from === "opencrate" && pending?.ids.length && waitForAnalysis) {
      error = "";
      try {
        if (!(await analyseFirst())) {
          busy = "";
          error = "The songs are analysed now and the preview changed: check it, then export again.";
          return;
        }
      } catch (e) {
        busy = "";
        error = String(e);
        return;
      }
    }
    busy = "Exporting…";
    error = "";
    progress = null;
    speed = 0;
    try {
      result = await track("Exporting to the stick…", stickExportApply(source ?? { kind: "rekordbox_db", path: null }, from === "opencrate", stick, chosen.paths, preview, toEngine && profile ? profile : null, removeStickOnly));
      preview = null;
      window.dispatchEvent(new Event("krate:devices-changed"));
      await loadDrives();
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  async function eject(d: Drive) {
    busy = "Ejecting…";
    error = "";
    try {
      await track(`Ejecting ${d.name}…`, stickEject(d.root));
      flash(`${d.name} was ejected: you can unplug it now.`, 8000);
      window.dispatchEvent(new Event("krate:devices-changed"));
      result = null;
      preview = null;
      await loadDrives();
    } catch (e) {
      error = `Couldn't eject ${d.name}: ${e}`;
    } finally {
      busy = "";
    }
  }
</script>

<div class="stick">
  <section class="pane left">
    <div class="subnav big direction" role="tablist" aria-label="Direction">
      <button role="tab" aria-selected={direction === "export"} class:on={direction === "export"}
        onclick={() => ((direction = "export"), (error = ""))}>Export to stick</button>
      <button role="tab" aria-selected={direction === "import"} class:on={direction === "import"}
        onclick={() => ((direction = "import"), (error = ""))}>Import from stick</button>
    </div>
    {#if direction === "export"}
      <header>
        <h2>Playlists to export</h2>
        <span class="libs">
          <label class="chip" class:on={from === "opencrate"}>
            <input type="radio" name="from" checked={from === "opencrate"}
              onchange={() => ((from = "opencrate"), void loadOutline())} /> OpenCrate
          </label>
          <label class="chip" class:on={from === "rekordbox"} class:off={!rekordboxFound}>
            <input type="radio" name="from" checked={from === "rekordbox"} disabled={!rekordboxFound}
              onchange={() => ((from = "rekordbox"), void loadOutline())} /> Rekordbox
          </label>
        </span>
        <label class="all">
          <input type="checkbox" checked={isAll(outline, selected)} disabled={!outline.length}
            onchange={(e) => (selected = e.currentTarget.checked ? allOf(outline) : [])} /> All playlists
        </label>
      </header>
      <div class="tree">
        {#if outline.length}
          <PlaylistPicker nodes={outline} bind:selected />
        {:else}
          <p class="muted">{error || "Loading playlists…"}</p>
        {/if}
      </div>
    {:else}
      <header>
        <h2>Playlists on {drive?.name ?? "the stick"}</h2>
        {#if formatsOf(drive).length > 1}
          <span class="libs">
            {#each formatsOf(drive) as f (f)}
              <label class="chip" class:on={formats.includes(f)}>
                <input type="checkbox" checked={formats.includes(f)}
                  onchange={(e) => (formats = e.currentTarget.checked ? [...formats, f] : formats.filter((x) => x !== f))} />
                {FORMAT_NAMES[f]}
              </label>
            {/each}
          </span>
        {:else if drive}
          <span class="muted">{formatsOf(drive).map((f) => FORMAT_NAMES[f]).join(", ") || "no library"}</span>
        {/if}
        <label class="all">
          <input type="checkbox" checked={isAll(stickOutline, stickSelected)} disabled={!stickOutline.length}
            onchange={(e) => (stickSelected = e.currentTarget.checked ? allOf(stickOutline) : [])} /> All playlists
        </label>
      </header>
      <div class="tree">
        {#if !drive || !(drive.rekordbox || drive.engine)}
          <p class="muted">Choose a stick with a Rekordbox export or an Engine DJ library.</p>
        {:else if stickOutline.length}
          <PlaylistPicker nodes={stickOutline} bind:selected={stickSelected} {badges} />
        {:else}
          <p class="muted">{error || "Reading the stick…"}</p>
        {/if}
      </div>
    {/if}
  </section>

  <section class="pane right">
    <header>
      <h2>Drives</h2>
      <button class="icon" onclick={loadDrives} title="Look for drives again" aria-label="Refresh">↻</button>
    </header>
    <div class="drives" role="listbox" aria-label="Drives">
      {#each drives as d (d.root)}
        <div class="drive" class:on={d.root === stick} role="option" aria-selected={d.root === stick} tabindex="0"
          onclick={() => (stick = d.root)} onkeydown={(e) => e.key === "Enter" && (stick = d.root)}>
          <div class="drive-top">
            <span class="name">{d.name}</span>
            {#if d.rekordbox}<span class="badge">Rekordbox</span>{/if}
            {#if d.engine}<span class="badge">Engine DJ</span>{/if}
            <button class="icon eject" title="Eject {d.name}" aria-label="Eject {d.name}" disabled={busy !== ""}
              onclick={(e) => (e.stopPropagation(), eject(d))}>⏏</button>
          </div>
          {#if d.total_bytes && d.free_bytes !== null}
            <div class="space"><div class="used" style:width="{100 - (d.free_bytes / d.total_bytes) * 100}%"></div></div>
            <span class="muted small">{gb(d.free_bytes)} free of {gb(d.total_bytes)}</span>
          {/if}
        </div>
      {:else}
        <p class="muted">No drives connected. Plug in a stick and press ↻.</p>
      {/each}
    </div>

    {#if direction === "import"}
      <h3>Import into</h3>
      <div class="formats">
        {#each targets as t (t.id)}
          <label class="chip" class:on={target === t.id}>
            <input type="radio" name="target" value={t.id} bind:group={target} /> {t.name} <span class="muted">this computer</span>
          </label>
        {:else}
          <span class="muted">Add Rekordbox or Engine DJ to OpenCrate first.</span>
        {/each}
      </div>
    {:else if drive}
      <div class="formats">
        <label class="chip" class:on={toRekordbox}>
          <input type="checkbox" bind:checked={toRekordbox} /> Rekordbox <span class="muted">Pioneer</span>
        </label>
        <label class="chip" class:on={toEngine}
          title={drive.engine ? "" : "This stick has no Engine DJ library yet: exporting creates a new one"}>
          <input type="checkbox" bind:checked={toEngine} /> Engine DJ <span class="muted">Denon</span>
        </label>
      </div>
      {#if toEngine}
        <label class="profile">
          <span class="muted">Player preferences (Engine DJ)</span>
          <select bind:value={profile}>
            <option value="">Keep the stick's own</option>
            {#each profiles as p (p)}<option value={p}>Use "{p}" from this computer</option>{/each}
          </select>
        </label>
      {/if}
    {/if}

    <div class="info">
      {#if error}<p class="banner error">{error}</p>{/if}
      {#if direction === "import"}
        {#if imported}
          <h3>{imported.onlyVersions ? `Updated ${targetName}` : `Imported into ${targetName}`}</h3>
          {#if !imported.onlyVersions}<p>{imported.playlists} new playlists, {imported.tracks} tracks added{imported.copied ? ` (${imported.copied} copied from the stick into your import folder)` : ""}{imported.saved_in.length ? ` · saved in ${imported.saved_in.join(", ")}` : ""}</p>{/if}
          {#each imported.skipped as s}<p class="small warn-text">{s}</p>{/each}
          {#if imported.versions}
            {@const v = imported.versions}
            <p class="small muted">
              Looked at {v.songs} songs.
              {v.stored ? `Kept ${v.stored} new versions of cues, grids and track info.` : "Nothing new to keep: OpenCrate already had every version."}
              {v.chosen
                ? `${v.chosen} choices changed to follow your settings (Settings → General).`
                : "No choice changed: the songs already use what your settings say."}
              {v.filled ? ` Tempo, key or preview filled in for ${v.filled} songs.` : ""}
            </p>
            {#if v.uncertain}
              <details class="small">
                <summary>{v.uncertain} tracks look like songs OpenCrate has, but not for certain: nothing was kept for them</summary>
                <ul>{#each v.uncertain_names as n}<li>{n}</li>{/each}</ul>
              </details>
            {/if}
            {#each v.unusable as u}<p class="small warn-text">{u}</p>{/each}
            {#each v.skipped as u}<p class="small warn-text">Couldn't read {u}</p>{/each}
          {/if}
        {:else if importPlan}
          {@const plan = importPlan}
          {@const missing = plan.playlists.reduce((n, p) => n + p.missing.length, 0)}
          {@const brought = new Set(plan.playlists.flatMap((p) => p.brought)).size}
          <h3>Preview · into {targetName}</h3>
          {#if brought}
            <p class="small muted">Only adds: nothing is removed from the stick or from {targetName}. {brought} track{brought === 1 ? "" : "s"} only the stick has will be copied into your import folder (Settings → General).</p>
          {:else}
            <p class="small muted">Only adds: nothing is removed or copied from the stick. A backup is made first.</p>
          {/if}
          <table class="plan small">
            <tbody>
              {#each plan.playlists as p (p.stick_path)}
                <tr>
                  <td title={p.stick_path}>{p.path}</td>
                  <td>{p.exists ? (p.added ? `+${p.added} tracks` : "up to date") : `new · ${p.matched + p.brought.length} tracks`}{p.brought.length ? ` (${p.brought.length} to copy)` : ""}</td>
                  <td class="warn-text">{p.missing.length ? `${p.missing.length} not on this computer` : ""}</td>
                </tr>
              {/each}
            </tbody>
          </table>
          {#if missing}
            <details class="warn">
              <summary>{missing} tracks aren't in {targetName} and are left out</summary>
              <ul class="small">
                {#each plan.playlists.filter((p) => p.missing.length) as p}
                  <li><b>{p.path}:</b> {p.missing.join(", ")}</li>
                {/each}
              </ul>
            </details>
          {/if}
        {:else if overview}
          {@const o = overview}
          <h3>Songs on {drive?.name ?? "the stick"}</h3>
          <p class="small muted">
            {o.libraries.map((l) => `${SHORT_NAMES[l.format]}: ${l.tracks} tracks`).join(" · ")}. The same song in several libraries counts once; songs are
            recognised by their audio, not their file names.
          </p>
          <ul class="songs small">
            <li><b>{o.songs.total}</b> songs in all</li>
            <li><b>{o.songs.in_opencrate}</b> already in OpenCrate</li>
            {#if o.songs.on_computer}<li><b>{o.songs.on_computer}</b> new to OpenCrate, but their files are already on this computer and stay where they are</li>{/if}
            <li><b>{o.songs.to_copy}</b> new{o.songs.to_copy ? `, ${mb(o.songs.to_copy_bytes)} to copy into your import folder` : ""}</li>
          </ul>
          {#if o.songs.maybe_same}
            <p class="small muted">{o.songs.maybe_same} songs only share a title with one in OpenCrate; they are treated as new.</p>
          {/if}
          {#if o.duplicates.length}
            <details class="warn" open>
              <summary>{o.duplicates.length} songs are on the stick more than once ({mb(o.duplicates.reduce((n, d) => n + d.extra_bytes, 0))} of extra copies)</summary>
              <p class="small">Each is imported once. The copies stay on the stick for now; a later Check USB stick can clean them up.</p>
              <ul class="small">
                {#each o.duplicates as d}<li>{d.name} · {d.copies} copies</li>{/each}
              </ul>
            </details>
          {/if}
        {/if}
      {:else if result}
        <h3>Exported to {drive?.name ?? "the stick"}</h3>
        {#if result.rekordbox}
          {@const r = result.rekordbox}
          <p><b>Rekordbox:</b> {r.summary.playlists.length} playlists, {r.summary.tracks} tracks ({r.copied} copied, {r.kept} already there){r.onelibrary ? "" : " · newer players' database not written"}</p>
        {/if}
        {#if result.profile}
          <p><b>Player preferences:</b> "{result.profile}" from this computer is on the stick now.</p>
        {/if}
        {#if result.engine}
          {@const e = result.engine}
          <p><b>Engine DJ:</b> {e.tracks_added.length} tracks added, {e.playlists_created.length} playlists created, {e.playlists_changed.length} changed</p>
        {/if}
      {:else if preview}
        <h3>Preview</h3>
        <p class="next">Nothing written yet: click <b>Export to {drive?.name ?? "the stick"}</b> below to write this to the stick.</p>
        {#if pending?.ids.length}
          <div class="warn">
            <p><b>{pending.ids.length} songs haven't been analysed yet</b>: without a beatgrid they'd go on the stick as they are ({pending.titles.join(", ")}{pending.ids.length > pending.titles.length ? ", …" : ""}).
              {waitForAnalysis ? "Export will analyse them first (Settings → Sync)." : "Settings → Sync can make Export wait for the analysis."}</p>
            <button class="second" onclick={runAnalyse} disabled={busy !== ""}>Analyse now</button>
          </div>
        {/if}
        {#if preview.rekordbox}
          {@const r = preview.rekordbox}
          <p><b>Rekordbox:</b> {r.playlists.length} playlists, {r.tracks} tracks{r.kept_from_stick.length ? ` (${r.kept_from_stick.length} already on the stick, refreshed)` : ""}</p>
          {#if r.dropped_from_stick.length}
            <details class="warn">
              <summary>{r.dropped_from_stick.length} stick playlists aren't in your library and leave the stick's list</summary>
              <p class="small">Their music stays on the stick: {r.dropped_from_stick.join(", ")}</p>
            </details>
          {/if}
          {#if r.stick_only_songs.length}
            {@const n = r.stick_only_songs.reduce((t, [, c]) => t + c, 0)}
            <div class="warn sayso">
              <p class="small">
                <b>{n} song{n === 1 ? "" : "s"} on the stick {n === 1 ? "isn't" : "aren't"} in your library any more</b> (removed from it, or never in it), in
                {r.stick_only_songs.length === 1 ? "a playlist" : `${r.stick_only_songs.length} playlists`} the stick keeps:
                {r.stick_only_songs.map(([p, c]) => `${p} (${c})`).join(", ")}. The export rewrites those playlists from your library, so the
                {n === 1 ? "song leaves them" : "songs leave them"}; the music files stay on the stick.
              </p>
              <label class="option small">
                <input type="checkbox" bind:checked={removeStickOnly} />
                <span>Remove {n === 1 ? "it" : "them"} from the stick's playlists</span>
              </label>
              <p class="small muted">To keep them instead, import those playlists from the stick first (Import from stick), then export again.</p>
            </div>
          {/if}
          {#if r.skipped.length}
            <details>
              <summary>{r.skipped.length} tracks left out</summary>
              <ul class="small">{#each r.skipped as [name, why]}<li>{name} — {why}</li>{/each}</ul>
            </details>
          {/if}
        {/if}
        {#if preview.engine}
          {#if !preview.engine.has_library}
            <p class="warn"><b>Engine DJ:</b> this stick has no Engine DJ library, so a new one is created (or open the stick in Engine DJ once and export again, to let Engine DJ set it up).</p>
          {/if}
          <p><b>Engine DJ:</b> {preview.engine.playlists.length} playlists, {preview.engine.tracks} tracks, <b>{preview.engine.new_tracks} new</b> (the rest are on the stick already; nothing removed)</p>
          {#if preview.engine.updated}
            <p class="small"><b>{preview.engine.updated}</b> tracks already on the stick get their changed info (title, artist, rating, ...) from your library.</p>
          {/if}
          {#if preview.engine.waveforms}
            <p class="small"><b>{preview.engine.waveforms}</b> tracks already on the stick get their waveform, so Engine DJ doesn't analyse them again.</p>
          {/if}
          {#if preview.engine.new_names.length}
            <details>
              <summary>{preview.engine.new_names.length} tracks Engine DJ doesn't have on the stick yet</summary>
              <ul class="small">{#each preview.engine.new_names as n}<li>{n}</li>{/each}</ul>
            </details>
          {/if}
        {/if}
      {:else if contents}
        <h3>On this stick</h3>
        <div class="contents">
          <details>
            <summary>Rekordbox · {contents.rekordbox.length} playlists</summary>
            <ul class="small">{#each contents.rekordbox as p}<li>{p}</li>{/each}</ul>
          </details>
          <details>
            <summary>Engine DJ · {contents.engine.length} playlists</summary>
            <ul class="small">{#each contents.engine as p}<li>{p}</li>{/each}</ul>
          </details>
        </div>
      {/if}
    </div>
  </section>

  <footer class="bar">
    {#if busy && progress}
      {@const p = progress}
      <div class="run">
        <div class="meter" role="progressbar" aria-valuemin={0} aria-valuemax={p.total} aria-valuenow={p.done}>
          <div class="fill" style:width="{(p.done / p.total) * 100}%"></div>
          <span class="count">
            <b>{Math.floor((p.done / p.total) * 100)}%</b>
            <span>{partName(p)} · {p.done} / {p.total} tracks</span>
          </span>
        </div>
        <div class="now small">
          <span class="what" title={p.file}>
            {#if p.part === "waveform"}
              <span class="muted">Making the waveform of</span> {p.file}
            {:else}
              <span class="muted">{p.copied ? "Copied" : "Already on stick"}</span> {p.file}
              {#if p.playlists.length}<span class="muted"> → </span>{p.playlists.join(", ")}{/if}
            {/if}
          </span>
          <span class="rate">{p.part === "waveform" ? "" : `${speed > 0 ? `${mb(speed)}/s` : "–"} · ${mb(p.bytes)} written`}{eta ? ` · ${eta}` : ""}</span>
        </div>
      </div>
    {:else if busy === "Exporting…"}
      <div class="run">
        <div class="meter" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={0}>
          <span class="count"><b>0%</b><span>Backing up the stick's database and getting ready…</span></span>
        </div>
      </div>
    {:else if direction === "import"}
      <span><b>{toImport.length}</b> playlists selected on {drive?.name ?? "the stick"}</span>
    {:else}
      <span>
        <b>{chosen.paths.length}</b> playlists · <b>~{gb(chosen.bytes)}</b> selected
        {#if !fits}<span class="warn-text"> · more than the stick's free space</span>{/if}
      </span>
    {/if}
    {#if direction === "import"}
      {#if importPlan}
        {@const intoOwn = targets.find((t) => t.id === target)?.kind === "opencrate"}
        {#if intoOwn}
          <button class="second" onclick={runVersionsOnly} disabled={busy !== ""}
            title="Keeps the libraries' cues, grids and info for the songs OpenCrate has and applies your defaults to the songs in the ticked playlists (all songs if none are ticked), replacing earlier choices (also ones analysed by OpenCrate). Imports no playlists and copies no files.">
            Update cues and grids only</button>
        {/if}
        <button class="primary" onclick={runImport} disabled={busy !== "" || !importPlan.edits.length}>
          {busy || (importPlan.edits.length ? `Import into ${targetName}` : "Nothing to import")}</button>
      {:else}
        {#if targets.find((t) => t.id === target)?.kind === "opencrate"}
          <button class="second" onclick={runVersionsOnly} disabled={!stick || !formats.length || busy !== ""}
            title="Keeps the libraries' cues, grids and info for the songs OpenCrate has and applies your defaults to the songs in the ticked playlists (all songs if none are ticked), replacing earlier choices (also ones analysed by OpenCrate). Imports no playlists and copies no files.">
            Update cues and grids only</button>
        {/if}
        <button class="primary" onclick={runImportPreview} disabled={!stick || target === null || !toImport.length || busy !== ""}>
          {busy || "Preview"}</button>
      {/if}
    {:else if preview}
      <button
        class="primary"
        onclick={runExport}
        disabled={busy !== "" || needsSayso}
        title={needsSayso ? "Tick \"Remove them from the stick's playlists\" in the preview first, or import those playlists from the stick" : ""}
        >{busy || `Export to ${drive?.name ?? "stick"}`}</button
      >
    {:else}
      <button class="primary" onclick={runPreview}
        disabled={!stick || !chosen.paths.length || (!toRekordbox && !toEngine) || busy !== ""}>{busy || "Preview"}</button>
    {/if}
  </footer>
</div>

<style>
  .profile {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 8px 0 0;
    font-size: 12px;
  }
  .profile select {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
  }
  .stick {
    display: grid;
    grid-template-columns: 1fr 1fr;
    grid-template-rows: 1fr auto;
    height: 100%;
    min-height: 0;
  }
  .pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 12px 16px;
  }
  .left {
    border-right: 1px solid var(--border);
  }
  header {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin-bottom: 8px;
  }
  h2 {
    font-size: 15px;
    margin: 0;
  }
  h3 {
    font-size: 13px;
    margin: 12px 0 6px;
  }
  .tree {
    flex: 1;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 6px;
  }
  .all {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
  }
  .next {
    padding: 6px 10px;
    border-left: 3px solid var(--accent);
    background: var(--accent-bg);
  }
  .plan {
    width: 100%;
    border-collapse: collapse;
  }
  .plan td {
    padding: 2px 8px 2px 0;
    border-bottom: 1px solid var(--border);
  }
  .plan td:first-child {
    width: 55%;
  }
  .icon {
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 15px;
    padding: 0 6px;
    border-radius: 4px;
  }
  .icon:hover:not(:disabled) {
    color: var(--text);
    background: var(--hover);
  }
  header .icon {
    margin-left: auto;
  }
  .drives {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 40%;
    overflow-y: auto;
  }
  .drive {
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 8px 10px;
    cursor: pointer;
  }
  .drive.on {
    border-color: var(--accent);
    background: var(--accent-bg);
  }
  .drive-top {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .name {
    font-weight: 600;
  }
  .libs {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .songs {
    margin: 4px 0 8px;
    padding-left: 18px;
  }
  .badge {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--hover);
    color: var(--muted);
  }
  .eject {
    margin-left: auto;
  }
  .space {
    height: 4px;
    border-radius: 2px;
    background: var(--hover);
    margin: 6px 0 2px;
    overflow: hidden;
  }
  .used {
    height: 100%;
    background: var(--accent);
  }
  .small {
    font-size: 12px;
  }
  .formats {
    display: flex;
    gap: 8px;
    margin: 12px 0 4px;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 4px 10px;
    cursor: pointer;
  }
  .chip.on {
    border-color: var(--accent);
  }
  .chip.off {
    opacity: 0.5;
    cursor: default;
  }
  .info {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }
  .info p {
    margin: 4px 0;
  }
  .contents details,
  .info details {
    margin: 4px 0;
  }
  .warn summary,
  .warn-text {
    color: var(--warn-text, var(--warn));
  }
  .sayso {
    margin: 6px 0;
    padding: 8px 10px;
    border: 1px solid var(--warn-border, var(--warn));
    border-radius: 3px;
    background: var(--warn-bg, transparent);
  }
  .sayso .option {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 0 2px;
    cursor: pointer;
  }
  .bar {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 16px;
    min-height: 46px;
    padding: 6px 16px;
    border-top: 1px solid var(--border);
    background: var(--panel);
  }
  .run {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  /* A plain rectangle filling left to right, the count on top. */
  .meter {
    position: relative;
    height: 22px;
    border: 1px solid var(--border);
    border-radius: 0;
    background: var(--hover);
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s linear;
  }
  .count {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 8px;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text);
  }
  .now {
    display: flex;
    gap: 12px;
  }
  .what {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rate {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  /* The screen's main action: filled, as tall as the bar's row. */
  .bar button.primary {
    margin-left: auto;
    align-self: stretch;
    min-width: 200px;
    padding: 0 28px;
    border: none;
    border-radius: 3px;
    background: var(--accent-solid);
    color: var(--accent-text);
    font: inherit;
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
  }
  /* The other action beside it: outlined, same height, left of the main one. */
  .bar button.second {
    margin-left: auto;
    align-self: stretch;
    padding: 0 20px;
    border: 1px solid var(--accent);
    border-radius: 3px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }
  .bar button.second:hover:not(:disabled) {
    background: var(--hover);
  }
  .bar button.second:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .bar button.second + button.primary {
    margin-left: 0;
  }
  .bar button.primary:hover:not(:disabled) {
    filter: brightness(1.1);
  }
  .bar button.primary:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
