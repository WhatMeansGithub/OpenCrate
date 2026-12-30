<script lang="ts">
  import ImportPicker from "$lib/features/library/ImportPicker.svelte";
  import type { ImportChoice } from "$lib/features/library/importChoice";
  import { track } from "$lib/status.svelte";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import "$lib/themes.css";
  import { onMount } from "svelte";
  import { applyAccent, applyCachedAccent, applyCachedTheme, applyTheme } from "$lib/theme";
  import { open } from "@tauri-apps/plugin-dialog";
  import { ask } from "$lib/dialog.svelte";
  import ConfirmDialog from "$lib/ConfirmDialog.svelte";
  import { startCloseGuard } from "$lib/closeGuard.svelte";
  import { detectLibraries, foundLibraries, getSettings, setupNeeded, type FoundLibrary, newerLibrary, openDownloads, importEngineDj, importRekordboxDb, importRekordboxXml, importTraktorNml, listSources, listPlaylists, addMusic as addMusicToLibrary, dataProblem as dataProblemApi, useStandardDataFolder, playlistPath, refreshSources, removeSource, isDevice, canEditPlaylists, type DetectedLibraries, type ImportSummary, type Source } from "$lib/api";
  import SettingsView from "$lib/SettingsView.svelte";
  import Sidebar from "$lib/features/library/Sidebar.svelte";
  import StatusBar from "$lib/StatusBar.svelte";
  import { activeFeatures, loadFeatures } from "$lib/features/state.svelte";
  import type { AppContext } from "$lib/features/types";
  import { loadUi, ui } from "$lib/ui.svelte";
  import UpdateBanner from "$lib/UpdateBanner.svelte";
  import AfterUpdate from "$lib/whatsnew/AfterUpdate.svelte";
  import SetupWizard from "$lib/SetupWizard.svelte";
  import SelectMenus from "$lib/SelectMenus.svelte";
  import { startUpdates } from "$lib/updates.svelte";
  import FolderTable from "$lib/features/library/FolderTable.svelte";
  import TrackTable from "$lib/features/library/TrackTable.svelte";
  import FoundLibraries from "$lib/features/library/FoundLibraries.svelte";
  import BatteryStatus from "$lib/BatteryStatus.svelte";
  import { SIDEBAR_DEFAULT, SIDEBAR_MAX, SIDEBAR_MIN, layout, loadLayout, saveLayout } from "$lib/features/library/layout.svelte";

  // "library", "settings", or a feature's id (its tab).
  let view = $state("library");
  let section = $state<string | undefined>(undefined);
  const tabs = $derived(
    activeFeatures()
      .filter((f) => f.tab)
      .sort((a, b) => a.tab!.order - b.tab!.order),
  );
  const openTab = $derived(tabs.find((f) => f.id === view));
  // Tabs stay mounted once opened (just hidden), so a task started in one
  // keeps its state and progress while you look at another.
  let visited = $state<string[]>([]);
  function show(tab: string, sec?: string) {
    view = tab;
    if (tabs.some((f) => f.id === tab) && !visited.includes(tab)) visited = [...visited, tab];
    section = sec;
  }

  // Performance mode (the player's button): on the library, the player sits
  // on top and the tab bar is hidden.
  const performing = $derived(ui.performance && view === "library");

  // Features can ask for a tab (their track actions can't reach `show`).
  $effect(() => {
    const onShow = (e: Event) => {
      const tab = (e as CustomEvent<string>).detail;
      if (typeof tab === "string") show(tab);
    };
    window.addEventListener("krate:show-tab", onShow);
    return () => window.removeEventListener("krate:show-tab", onShow);
  });

  let sources: Source[] = $state([]);
  let selectedSource: number | null = $state(null);
  let selectedPlaylist: number | null = $state(null);
  /** An open smart playlist (never together with a playlist). */
  let selectedSmart: number | null = $state(null);
  /** An open music folder: shown instead of the selected library. */
  let selectedFolder: string | null = $state(null);
  let searchInput = $state("");
  let search = $state("");
  let busy = $state("");
  let notice = $state("");
  let error = $state("");
  // Bumped after libraries are re-imported so the track list reloads.
  let revision = $state(0);
  let refreshing = $state(false);

  /** The playlist at `path` ("Folder / Name") in library `sourceId`. */
  async function findPlaylist(sourceId: number, path: string): Promise<number | null> {
    const rows = await listPlaylists(sourceId).catch(() => []);
    const byId = new Map(rows.map((r) => [r.id, r]));
    const pathOf = (r: (typeof rows)[number]): string => {
      const parent = r.parent_id !== null ? byId.get(r.parent_id) : undefined;
      return parent ? `${pathOf(parent)} / ${r.name}` : r.name;
    };
    return rows.find((r) => !r.is_folder && pathOf(r) === path)?.id ?? null;
  }

  /** Re-import database libraries that changed (startup, after a sync or restore). */
  // A feature changed libraries outside a command we waited for (e.g.
  // automatic sync): re-import them.
  $effect(() => {
    const onChanged = () => void refreshChanged();
    window.addEventListener("krate:libraries-changed", onChanged);
    return () => window.removeEventListener("krate:libraries-changed", onChanged);
  });

  // Tracks were removed from OpenCrate's library: the counts changed.
  $effect(() => {
    const onSources = () => void loadSources();
    window.addEventListener("krate:sources-reload", onSources);
    return () => window.removeEventListener("krate:sources-reload", onSources);
  });

  // A feature changed tracks (e.g. analysis found tempos): reload the list.
  $effect(() => {
    const onTracks = () => (revision += 1);
    window.addEventListener("krate:tracks-changed", onTracks);
    return () => window.removeEventListener("krate:tracks-changed", onTracks);
  });

  // Asked again while refreshing: run once more after, so the last change
  // isn't missed.
  let refreshAgain = false;
  async function refreshChanged() {
    if (refreshing) {
      refreshAgain = true;
      return;
    }
    refreshing = true;
    try {
      // Playlist ids change on re-import: remember the open one by its path.
      const openPath = selectedPlaylist !== null ? await playlistPath(selectedPlaylist).catch(() => null) : null;
      const refreshed = await track("Checking libraries for changes…", refreshSources());
      if (refreshed.length > 0) {
        if (selectedSource !== null && refreshed.some((r) => r.source.id === selectedSource)) {
          selectedPlaylist = openPath ? await findPlaylist(selectedSource, openPath) : null;
        }
        await loadSources();
        revision += 1;
      }
    } catch (e) {
      error = `Couldn't update libraries: ${e}`;
    } finally {
      refreshing = false;
      if (refreshAgain) {
        refreshAgain = false;
        void refreshChanged();
      }
    }
  }

  // Libraries on this computer that aren't in OpenCrate yet (asked about once
  // per session, unless the user chose "Don't ask again").
  let found: FoundLibrary[] = $state([]);
  function checkFound() {
    foundLibraries()
      .then((f) => (found = f))
      .catch(() => {});
  }
  async function addFound(libs: FoundLibrary[]) {
    for (const l of libs) {
      // Each app's importer; a new app adds its line here.
      if (l.app === "rekordbox_db") await runImport(() => importRekordboxDb(l.path));
      else if (l.app === "engine_dj") await runImport(() => importEngineDj(l.path));
      else if (l.app === "traktor_nml") await runImport(() => importTraktorNml(l.path));
    }
  }

  // Back in OpenCrate's window: pick up changes made meanwhile in a DJ app
  // (cheap: only libraries whose files changed are re-read).
  let lastFocusCheck = 0;
  function onWindowFocus() {
    if (Date.now() - lastFocusCheck < 10_000) return;
    lastFocusCheck = Date.now();
    void refreshChanged();
  }

  // DJ libraries found in their default locations.
  let detected: DetectedLibraries = $state({ rekordbox_db: null, engine_dj: null, traktor_nml: null, traktor_folder: null });

  // Debounce: only search once the user pauses typing for 150 ms.
  $effect(() => {
    const value = searchInput;
    const timer = setTimeout(() => (search = value.trim()), 150);
    return () => clearTimeout(timer);
  });

  /** OpenCrate's own library is always there; "nothing imported" means no
   * DJ library and no music in it. */
  const nothingYet = $derived(sources.every((s) => s.kind === "opencrate" && s.track_count === 0));
  const hasDjLibrary = $derived(sources.some((s) => s.kind !== "opencrate"));

  async function loadSources() {
    sources = await listSources();
    // Always show one library: an unfiltered view would list every track
    // once per library it's in. A DJ library first, else OpenCrate's own.
    if (selectedSource === null || !sources.some((s) => s.id === selectedSource)) {
      const own = (s: Source) => s.kind === "opencrate";
      selectedSource = (sources.find((s) => !isDevice(s) && !own(s)) ?? sources.find((s) => !isDevice(s)) ?? sources[0])?.id ?? null;
      selectedPlaylist = null;
      selectedSmart = null;
    }
  }

  applyCachedTheme();
  applyCachedAccent();
  getSettings()
    .then((s) => {
      applyTheme(s.theme);
      applyAccent(s.accent);
    })
    .catch(() => {});

  // Library upgraded by a newer OpenCrate: show only the update notice.
  let tooOld = $state(false);
  // The chosen data folder isn't available (e.g. its drive is unplugged).
  let dataProblem: string | null = $state(null);
  let dataMessage = $state("");
  async function standardFolderInstead() {
    try {
      await useStandardDataFolder();
      await relaunch();
    } catch (e) {
      dataMessage = String(e);
    }
  }

  // Sidebar: drag its edge to resize; past the minimum it collapses.
  let resizing = $state(false);
  function startResize(e: PointerEvent) {
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    e.preventDefault();
    resizing = true;
    const left = (handle.parentElement as HTMLElement).getBoundingClientRect().left;
    const move = (ev: PointerEvent) => {
      const w = ev.clientX - left;
      if (w < SIDEBAR_MIN - 60) {
        // Collapsed: the handle disappears, so end the drag here.
        layout.sidebarCollapsed = true;
        up();
      } else {
        layout.sidebarCollapsed = false;
        layout.sidebarWidth = Math.round(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, w)));
      }
    };
    const up = () => {
      resizing = false;
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      saveLayout();
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  }
  function setCollapsed(on: boolean) {
    layout.sidebarCollapsed = on;
    saveLayout();
  }

  // A feature put a DJ library back (a cloud restore): read it again.
  $effect(() => {
    const restored = () => void ctx.refreshLibraries();
    window.addEventListener("krate:library-restored", restored);
    return () => window.removeEventListener("krate:library-restored", restored);
  });

  /** What feature screens can ask of the app. */
  const ctx: AppContext = {
    refreshLibraries: async () => {
      await refreshChanged();
      // OpenCrate's own library isn't a DJ file, so refreshChanged doesn't
      // see changes made to it (e.g. an import): reload counts and tracks.
      await loadSources();
      revision += 1;
    },
    show,
    subTabs: (parent) =>
      activeFeatures()
        .flatMap((f) => f.subTabs ?? [])
        .filter((t) => t.parent === parent)
        .sort((a, b) => a.order - b.order),
  };

  // First-run setup: offered once on a fresh install; Settings → General can
  // run it again (then with the current choices, nothing applied by itself).
  let setup = $state<{ fresh: boolean } | null>(null);
  function runSetupAgain() {
    setup = { fresh: false };
  }

  onMount(() => {
    setupNeeded()
      .then((needed) => {
        if (needed) setup = { fresh: true };
      })
      .catch(() => {});
    window.addEventListener("krate:run-setup", runSetupAgain);
    loadUi();
    loadFeatures();
    loadLayout();
    newerLibrary()
      .then((v) => (tooOld = v))
      .catch(() => {});
    dataProblemApi()
      .then((p) => (dataProblem = p))
      .catch(() => {});
    loadSources()
      .catch((e) => (error = String(e)))
      // After the first screen is up, bring database imports up to date,
      // then look for libraries that aren't in OpenCrate yet.
      .then(() => refreshChanged())
      .then(checkFound);
    lastFocusCheck = Date.now();
    window.addEventListener("focus", onWindowFocus);
    detectLibraries()
      .then((d) => (detected = d))
      .catch(() => {});
    startUpdates();
    startCloseGuard();
  });

  // Shared by all import buttons: run the import, then select the result.
  async function runImport(task: () => Promise<ImportSummary>) {
    error = "";
    notice = "";
    busy = "Importing…";
    try {
      const summary = await track("Importing library…", task());
      notice = `Imported ${summary.tracks.toLocaleString()} tracks and ${summary.playlists} playlists from ${summary.source.name}.`;
      await loadSources();
      selectedSource = summary.source.id;
      selectedFolder = null;
      selectedPlaylist = null;
      selectedSmart = null;
      // Reload the list even when this library was already showing.
      revision += 1;
      // Don't offer a library that was just added.
      found = found.filter((l) => l.path !== summary.source.path);
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  const importDb = () => runImport(() => importRekordboxDb());
  const importEngine = () => runImport(() => importEngineDj());

  async function importEngineFolder() {
    const path = await open({ title: "Choose an Engine Library folder", directory: true });
    if (typeof path !== "string") return;
    await runImport(() => importEngineDj(path));
  }

  async function importXml() {
    const path = await open({
      title: "Import Rekordbox XML",
      multiple: false,
      directory: false,
      filters: [{ name: "Rekordbox XML", extensions: ["xml"] }],
    });
    if (typeof path !== "string") return;
    await runImport(() => importRekordboxXml(path));
  }

  async function importTraktor() {
    const path = await open({
      title: "Import Traktor collection (collection.nml)",
      multiple: false,
      directory: false,
      defaultPath: detected.traktor_folder ?? undefined,
      filters: [{ name: "Traktor collection", extensions: ["nml"] }],
    });
    if (typeof path !== "string") return;
    await runImport(() => importTraktorNml(path));
  }

  function importChoice(choice: ImportChoice) {
    const run: Record<ImportChoice, () => Promise<void>> = {
      rekordbox_db: importDb,
      engine_dj: importEngine,
      traktor_nml: () => runImport(() => importTraktorNml(detected.traktor_nml!)),
      rekordbox_xml: importXml,
      traktor_file: importTraktor,
      engine_folder: importEngineFolder,
    };
    void run[choice]();
  }

  // Files dragged in from Finder / Explorer (the window's native file drop;
  // dragging inside the window is pointer-based, see `$lib/drag.svelte`):
  // folders become playlists. Files go where they're dropped: onto an
  // OpenCrate playlist or the OpenCrate library in the sidebar (that row
  // lights up while you hold them over it); elsewhere in the sidebar into
  // the library; over the track list into the OpenCrate playlist that's
  // open, else the library. A dropped file must never
  // make the window open it.
  let fileTarget: HTMLElement | null = null;
  /** The sidebar row (marked `data-oc-drop`) under a native drop position. */
  function dropRowAt(x: number, y: number): HTMLElement | null {
    // macOS reports the position in page pixels (measured 2026-10-25: it
    // moves 1:1 with the pointer on a 2x display); Windows in device pixels.
    const scale = navigator.userAgent.includes("Mac") ? 1 : window.devicePixelRatio;
    const el = document.elementFromPoint(x / scale, y / scale);
    return el?.closest<HTMLElement>("[data-oc-drop]") ?? null;
  }
  /** Is a native drop position over the sidebar (on a row that takes files or not)? */
  function overSidebar(x: number, y: number): boolean {
    const scale = navigator.userAgent.includes("Mac") ? 1 : window.devicePixelRatio;
    return !!document.elementFromPoint(x / scale, y / scale)?.closest("[data-oc-sidebar]");
  }
  function lightRow(row: HTMLElement | null) {
    if (row === fileTarget) return;
    fileTarget?.classList.remove("file-drop");
    row?.classList.add("file-drop");
    fileTarget = row;
  }
  $effect(() => {
    const block = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes("Files")) e.preventDefault();
    };
    window.addEventListener("dragover", block);
    window.addEventListener("drop", block);
    let off: (() => void) | undefined;
    let gone = false;
    getCurrentWebview()
      .onDragDropEvent(async (event) => {
        const p = event.payload;
        if (p.type === "enter" || p.type === "over") lightRow(dropRowAt(p.position.x, p.position.y));
        else if (p.type === "leave") lightRow(null);
        else if (p.type === "drop") {
          const row = dropRowAt(p.position.x, p.position.y);
          lightRow(null);
          if (!p.paths.length) return;
          const own = sources.find((s) => s.kind === "opencrate");
          let into: string | undefined;
          if (row) {
            into = row.dataset.ocDrop || undefined;
          } else if (overSidebar(p.position.x, p.position.y)) {
            // Dropped on a folder, another library or empty sidebar space:
            // not the open playlist, just the library.
            into = undefined;
          } else if (own && selectedSource === own.id && selectedPlaylist !== null) {
            into = await playlistPath(selectedPlaylist).catch(() => undefined);
          }
          await addPaths(p.paths, true, into);
        }
      })
      .then((f) => (gone ? f() : (off = f)))
      .catch(() => {});
    return () => {
      gone = true;
      off?.();
      window.removeEventListener("dragover", block);
      window.removeEventListener("drop", block);
    };
  });

  /** Pick music files or folders and add them to OpenCrate's own library. */
  async function addMusic(mode: "files" | "folder" | "playlists", intoPlaylist?: string) {
    try {
      const picked = await open(
        mode === "files"
          ? {
              title: "Add music to OpenCrate",
              multiple: true,
              filters: [{ name: "Music", extensions: ["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac"] }],
            }
          : { title: mode === "folder" ? "Add folders to OpenCrate" : "Add folders as playlists", multiple: true, directory: true },
      );
      if (!picked) return;
      await addPaths(Array.isArray(picked) ? picked : [picked], mode === "playlists", intoPlaylist);
    } catch (e) {
      error = `Couldn't add music: ${e}`;
    }
  }

  /** Add these files / folders to OpenCrate's own library (see `add_music`). */
  async function addPaths(paths: string[], foldersAsPlaylists: boolean, intoPlaylist?: string) {
    try {
      const r = await track("Adding music…", addMusicToLibrary(paths, foldersAsPlaylists, intoPlaylist));
      await loadSources();
      const own = sources.find((s) => s.kind === "opencrate");
      // From the folder browser: stay there, to add more.
      if (own && !intoPlaylist && selectedFolder === null) {
        selectedSource = own.id;
        selectedPlaylist = null;
      selectedSmart = null;
      }
      window.dispatchEvent(new Event("krate:playlists-reload"));
      revision += 1;
      const total = r.added + r.already_there;
      const plural = (n: number) => `${n.toLocaleString()} ${n === 1 ? "track" : "tracks"}`;
      const parts = intoPlaylist
        ? [`Added ${plural(total)} to "${intoPlaylist.split(" / ").pop()}"`]
        : [`Added ${plural(r.added)} to OpenCrate`];
      if (r.already_there) {
        parts.push(intoPlaylist ? `${r.added.toLocaleString()} new to OpenCrate` : `${r.already_there.toLocaleString()} were already there`);
      }
      if (r.playlists.length) parts.push(`playlists: ${r.playlists.join(", ")}`);
      if (r.converted) parts.push(`${r.converted.toLocaleString()} converted`);
      if (r.convert_skipped) parts.push(`${r.convert_skipped.toLocaleString()} left as they were`);
      if (r.convert_error) parts.push(`not converted: ${r.convert_error}`);
      notice = parts.join("; ") + (total === 0 ? ". No music files found." : ".");
    } catch (e) {
      error = `Couldn't add music: ${e}`;
    }
  }

  async function remove(source: Source) {
    const own = source.kind === "opencrate";
    const ok = await ask(
      own
        ? "This empties OpenCrate's own library: its tracks, playlists and (later) OpenCrate's analyses are deleted. Your music files and your Rekordbox/Engine DJ libraries are not touched."
        : "This only removes it from OpenCrate's list. Your Rekordbox/Engine DJ library and audio files are not touched.",
      { title: `Remove "${source.name}" from OpenCrate?`, kind: "warning", okLabel: "Remove" },
    );
    if (!ok) return;
    try {
      await removeSource(source.id);
      await loadSources();
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if dataProblem}
  <div class="too-old">
    <div class="box">
      <h1>OpenCrate's data folder isn't available</h1>
      <p>{dataProblem}</p>
      <p>
        OpenCrate hasn't opened anything else in its place, so nothing was changed. Connect the drive and restart, or go
        back to the standard folder (which holds your data as it was when you moved it away).
      </p>
      <p>
        <button class="secondary" onclick={() => relaunch()}>Restart OpenCrate</button>
        <button class="secondary" onclick={standardFolderInstead}>Use the standard folder</button>
      </p>
      {#if dataMessage}<p class="hint">{dataMessage}</p>{/if}
    </div>
  </div>
{:else if tooOld}
  <div class="too-old">
    <UpdateBanner />
    <div class="box">
      <h1>Please update OpenCrate</h1>
      <p>
        Your OpenCrate library was last opened by a newer version of OpenCrate, which updated it. This version can't read it,
        so it has left it untouched.
      </p>
      <p>Install the latest OpenCrate and everything will be back. Your DJ libraries and music files weren't touched.</p>
      <button class="secondary" onclick={() => openDownloads()}>Get the latest version</button>
    </div>
  </div>
{:else}
<div class="app" class:performing>
  <header>
    {#if !performing}
    <h1>OpenCrate</h1>
    <nav class="tabs">
      <button class:on={view === "library"} onclick={() => show("library")}>Library</button>
      {#each tabs as f (f.id)}
        <button class:on={view === f.id} onclick={() => show(f.id)}>{f.tab?.label}</button>
      {/each}
      <button class:on={view === "settings"} onclick={() => show("settings")}>Settings</button>
    </nav>
    {/if}
    {#if view === "library"}
    <input
      class="search"
      type="search"
      placeholder={selectedFolder !== null ? "Search file names in this folder…" : "Search title, artist, album, genre, label…"}
      bind:value={searchInput}
    />
    {#if !performing}
    <div class="actions">
      <ImportPicker {detected} busy={busy !== ""} onimport={importChoice} />
    </div>
    {/if}
    {/if}
    <div class="corner"><BatteryStatus /></div>
  </header>
  <UpdateBanner />
  <AfterUpdate />
  <SelectMenus />
  {#if setup}
    <SetupWizard fresh={setup.fresh} onclose={() => (setup = null)} />
  {/if}
  {#if found.length && hasDjLibrary}
    <FoundLibraries libraries={found} onadd={addFound} onclose={() => (found = [])} />
  {/if}

  {#if error || notice}
    <div class="banner" class:error>
      <span>{error || notice}</span>
      <button onclick={() => ((error = ""), (notice = ""))} aria-label="Dismiss">×</button>
    </div>
  {/if}

  {#each tabs.filter((f) => visited.includes(f.id)) as f (f.id)}
    {#if f.tab}
      <div class="full" class:off={view !== f.id}><f.tab.component {ctx} {section} /></div>
    {/if}
  {/each}
  {#if openTab?.tab}
    <!-- shown by the loop above -->
  {:else if view === "settings"}
    <div class="full"><SettingsView /></div>
  {:else}
  <div
    class="main"
    class:resizing
    style:grid-template-columns={layout.sidebarCollapsed ? "14px 1fr" : `${layout.sidebarWidth}px 1fr`}
  >
    <!-- Collapsing only hides the sidebar, so open folders and the scroll
         position are still there when it comes back. -->
    {#if layout.sidebarCollapsed}
      <button class="sidebar-strip" onclick={() => setCollapsed(false)} title="Show the sidebar" aria-label="Show the sidebar">›</button>
    {/if}
    <div class="sidebar-wrap" class:hidden={layout.sidebarCollapsed}>
      <Sidebar
        {sources}
        {selectedSource}
        {selectedPlaylist}
        {selectedSmart}
        {selectedFolder}
        onselect={(s, p) => ((selectedSource = s), (selectedPlaylist = p), (selectedSmart = null), (selectedFolder = null))}
        onselectsmart={(s, id) => ((selectedSource = s), (selectedPlaylist = null), (selectedSmart = id), (selectedFolder = null))}
        onselectfolder={(path) => ((selectedFolder = path), (selectedPlaylist = null), (selectedSmart = null))}
        onaddpaths={(paths, asPlaylists, into) => void addPaths(paths, asPlaylists, into)}
        onremove={remove}
        onaddmusic={addMusic}
        oncollapse={() => setCollapsed(true)}
        ondevices={async () => {
          await loadSources();
          revision += 1;
        }}
      />
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="sidebar-handle"
        onpointerdown={startResize}
        ondblclick={() => ((layout.sidebarWidth = SIDEBAR_DEFAULT), saveLayout())}
        title="Drag to resize the sidebar (double-click: standard width)"
      ></div>
    </div>
    <section>
      {#if selectedFolder !== null}
        <FolderTable
          path={selectedFolder}
          own={sources.find((s) => s.kind === "opencrate")?.id ?? null}
          {search}
          {revision}
          onopen={(path) => ((selectedFolder = path), (searchInput = ""), (search = ""))}
          onclose={() => (selectedFolder = null)}
          onadd={addPaths}
        />
      {:else if nothingYet}
        <div class="welcome">
          <h2>Welcome to OpenCrate</h2>
          <p>
            Import a DJ library to get started (OpenCrate only reads it; changes to your DJ apps are always previewed and
            backed up first), or add music straight to OpenCrate's own library with the + next to it in the sidebar.
          </p>
          <div class="welcome-actions">
            <ImportPicker {detected} busy={busy !== ""} onimport={importChoice} />
          </div>
          {#if busy}<p class="hint">{busy}</p>{/if}
        </div>
      {:else}
        <TrackTable
          sourceId={selectedSource}
          playlistId={selectedPlaylist}
          smartId={selectedSmart}
          editable={sources.some((s) => s.id === selectedSource && canEditPlaylists(s))}
          own={sources.some((s) => s.id === selectedSource && s.kind === "opencrate")}
          {search}
          {revision}
        />
      {/if}
    </section>
  </div>
  {/if}
  {#each activeFeatures() as f (f.id)}
    {#if f.panel}<f.panel page={view} {ctx} />{/if}
  {/each}
  <StatusBar onappclosed={() => void refreshChanged()} />
</div>
{/if}

<ConfirmDialog />

<style>
  /* The OpenCrate library or playlist a Finder file is held over. */
  :global(.file-drop) {
    outline: 1px solid var(--accent);
    background: var(--accent-bg);
  }
  .too-old {
    height: 100vh;
    display: flex;
    flex-direction: column;
    background: var(--bg);
    color: var(--text);
  }
  .too-old .box {
    margin: auto;
    max-width: 460px;
    padding: 28px 32px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
    line-height: 1.5;
  }
  .too-old h1 {
    margin: 0 0 12px;
    font-size: 20px;
  }
  .too-old button {
    margin-top: 8px;
    padding: 8px 16px;
    font: inherit;
    font-weight: 400;
    border: none;
    border-radius: 3px;
    background: var(--accent-solid);
    color: var(--accent-text);
    cursor: pointer;
  }

  /* An app, not a page: ⌘A must not paint the whole window. Text stays
     selectable where it's typed. */
  :global(body) {
    user-select: none;
    -webkit-user-select: none;
  }
  :global(input),
  :global(textarea),
  :global([contenteditable="true"]) {
    user-select: text;
    -webkit-user-select: text;
  }

  /* While something is dragged inside the window (src/lib/drag.svelte.ts). */
  :global(body.dragging),
  :global(body.dragging *) {
    user-select: none;
    -webkit-user-select: none;
    cursor: grabbing !important;
  }

  :global(body) {
    margin: 0;
    font-family: var(--font);
    background: var(--bg);
    color: var(--text);
    overflow: hidden;
  }
  .app {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--header-bg);
  }
  /* Performance mode: the library keeps a usable height under the player. */
  .app .main {
    min-height: 90px;
  }
  .app.performing .main {
    min-height: 130px;
  }
  .performing header {
    padding-block: 5px;
  }
  .tabs {
    display: flex;
    gap: 2px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 2px;
  }
  .tabs button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-size: 13px;
    padding: 4px 12px;
    border-radius: 7px;
    cursor: pointer;
  }
  .tabs button.on {
    background: var(--accent-bg);
    color: var(--text);
  }
  .full {
    flex: 1;
    min-height: 0;
  }
  .full.off {
    display: none;
  }
  h1 {
    font-size: 16px;
    margin: 0 8px 0 0;
    letter-spacing: 0.02em;
  }
  .search {
    flex: 1;
    max-width: 480px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 3px;
    color: var(--text);
    padding: 6px 10px;
    font: inherit;
    font-size: 13px;
  }
  .search:focus {
    outline: none;
    border-color: var(--accent);
  }
  .actions {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  /* Top right on every screen (the battery). */
  .corner {
    margin-left: auto;
    display: flex;
    align-items: center;
  }
  .corner:empty {
    display: none;
  }
  .banner {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 12px;
    font-size: 13px;
    background: var(--ok-bg);
    border-bottom: 1px solid var(--border);
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .banner button {
    background: none;
    border: none;
    color: inherit;
    font-size: 16px;
    cursor: pointer;
  }
  .main {
    flex: 1;
    display: grid;
    grid-template-columns: 260px 1fr;
    min-height: 0;
  }
  .main.resizing {
    cursor: col-resize;
    user-select: none;
  }
  .sidebar-wrap {
    position: relative;
    display: flex;
    min-width: 0;
    min-height: 0;
    border-right: 1px solid var(--border);
    background: var(--panel);
  }
  .sidebar-wrap.hidden {
    display: none;
  }
  .sidebar-wrap > :global(nav) {
    flex: 1;
    min-width: 0;
  }
  .sidebar-handle {
    position: absolute;
    top: 0;
    bottom: 0;
    right: -4px;
    width: 8px;
    cursor: col-resize;
    z-index: 5;
    touch-action: none;
  }
  .sidebar-handle:hover,
  .resizing .sidebar-handle {
    background: linear-gradient(90deg, transparent 3px, var(--accent) 3px, var(--accent) 5px, transparent 5px);
  }
  .sidebar-strip {
    border: none;
    border-right: 1px solid var(--border);
    background: var(--panel);
    color: var(--muted);
    font-size: 14px;
    padding: 0;
    cursor: pointer;
  }
  .sidebar-strip:hover {
    color: var(--text);
    background: var(--hover);
  }
  section {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .welcome {
    margin: auto;
    text-align: center;
  }
  .welcome h2 {
    margin-bottom: 4px;
  }
  .welcome p {
    color: var(--muted);
  }
  .welcome .hint {
    font-size: 12px;
  }
  .welcome-actions {
    display: flex;
    gap: 8px;
    justify-content: center;
    margin-top: 12px;
  }
</style>
