<script lang="ts">
  import { track } from "$lib/status.svelte";
  import "$lib/themes.css";
  import { onMount } from "svelte";
  import { applyCachedTheme, applyTheme } from "$lib/theme";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import { detectLibraries, getSettings, newerLibrary, openDownloads, importEngineDj, importRekordboxDb, importRekordboxXml, listSources, refreshSources, removeSource, type DetectedLibraries, type ImportSummary, type Source } from "$lib/api";
  import BackupsView from "$lib/features/backups/BackupsView.svelte";
  import CleanupView from "$lib/features/tidy/CleanupView.svelte";
  import SettingsView from "$lib/SettingsView.svelte";
  import TagChanges from "$lib/features/backups/TagChanges.svelte";
  import Sidebar from "$lib/features/library/Sidebar.svelte";
  import StatusBar from "$lib/StatusBar.svelte";
  import Player from "$lib/features/player/Player.svelte";
  import UpdateBanner from "$lib/UpdateBanner.svelte";
  import AfterUpdate from "$lib/whatsnew/AfterUpdate.svelte";
  import { startUpdates } from "$lib/updates.svelte";
  import SyncView from "$lib/features/sync/SyncView.svelte";
  import TrackTable from "$lib/features/library/TrackTable.svelte";
  import { SIDEBAR_DEFAULT, SIDEBAR_MAX, SIDEBAR_MIN, layout, loadLayout, saveLayout } from "$lib/features/library/layout.svelte";

  type View = "library" | "sync" | "cleanup" | "backups" | "settings";
  let view: View = $state("library");
  let backupsSection: "libraries" | "tags" = $state("libraries");

  let sources: Source[] = $state([]);
  let selectedSource: number | null = $state(null);
  let selectedPlaylist: number | null = $state(null);
  let searchInput = $state("");
  let search = $state("");
  let busy = $state("");
  let notice = $state("");
  let error = $state("");
  // Bumped after libraries are re-imported so the track list reloads.
  let revision = $state(0);
  let refreshing = $state(false);

  /** Re-import database libraries that changed (startup, after a sync or restore). */
  async function refreshChanged() {
    if (refreshing) return;
    refreshing = true;
    try {
      const refreshed = await track("Checking libraries for changes…", refreshSources());
      if (refreshed.length > 0) {
        // Playlist ids change on re-import; go back to the library view.
        if (refreshed.some((r) => r.source.id === selectedSource)) selectedPlaylist = null;
        await loadSources();
        revision += 1;
      }
    } catch (e) {
      error = `Couldn't update libraries: ${e}`;
    } finally {
      refreshing = false;
    }
  }

  // DJ libraries found in their default locations.
  let detected: DetectedLibraries = $state({ rekordbox_db: null, engine_dj: null });

  // Debounce: only search once the user pauses typing for 150 ms.
  $effect(() => {
    const value = searchInput;
    const timer = setTimeout(() => (search = value.trim()), 150);
    return () => clearTimeout(timer);
  });

  async function loadSources() {
    sources = await listSources();
    // Always show one library: an unfiltered view would list every track
    // once per library it's in.
    if (selectedSource === null || !sources.some((s) => s.id === selectedSource)) {
      selectedSource = sources[0]?.id ?? null;
      selectedPlaylist = null;
    }
  }

  applyCachedTheme();
  getSettings()
    .then((s) => applyTheme(s.theme))
    .catch(() => {});

  // Library upgraded by a newer Krate: show only the update notice.
  let tooOld = $state(false);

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

  onMount(() => {
    loadLayout();
    newerLibrary()
      .then((v) => (tooOld = v))
      .catch(() => {});
    loadSources()
      .catch((e) => (error = String(e)))
      // After the first screen is up, bring database imports up to date.
      .then(() => refreshChanged());
    detectLibraries()
      .then((d) => (detected = d))
      .catch(() => {});
    startUpdates();
  });

  // Shared by all import buttons: run the import, then select the result.
  async function runImport(task: () => Promise<ImportSummary>) {
    document.querySelectorAll("details.menu").forEach((d) => d.removeAttribute("open"));
    error = "";
    notice = "";
    busy = "Importing…";
    try {
      const summary = await track("Importing library…", task());
      notice = `Imported ${summary.tracks.toLocaleString()} tracks and ${summary.playlists} playlists from ${summary.source.name}.`;
      await loadSources();
      selectedSource = summary.source.id;
      selectedPlaylist = null;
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

  async function remove(source: Source) {
    // The dialog plugin's `ask`, not `window.confirm`: native webviews
    // don't all implement the browser dialogs.
    const ok = await ask(
      "This only removes it from Krate's list. Your Rekordbox/Engine DJ library and audio files are not touched.",
      { title: `Remove "${source.name}" from Krate?`, kind: "warning", okLabel: "Remove" },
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

{#if tooOld}
  <div class="too-old">
    <UpdateBanner />
    <div class="box">
      <h1>Please update Krate</h1>
      <p>
        Your Krate library was last opened by a newer version of Krate, which updated it. This version can't read it,
        so it has left it untouched.
      </p>
      <p>Install the latest Krate and everything will be back. Your DJ libraries and music files weren't touched.</p>
      <button onclick={() => openDownloads()}>Get the latest version</button>
    </div>
  </div>
{:else}
<div class="app">
  <header>
    <h1>Krate</h1>
    <nav class="tabs">
      <button class:on={view === "library"} onclick={() => (view = "library")}>Library</button>
      <button class:on={view === "sync"} onclick={() => (view = "sync")}>Sync</button>
      <button class:on={view === "cleanup"} onclick={() => (view = "cleanup")}>Tidy</button>
      <button class:on={view === "backups"} onclick={() => (view = "backups")}>Backups</button>
      <button class:on={view === "settings"} onclick={() => (view = "settings")}>Settings</button>
    </nav>
    {#if view === "library"}
    <input
      class="search"
      type="search"
      placeholder="Search title, artist, album, genre, label…"
      bind:value={searchInput}
    />
    <div class="actions">
      {#if busy}
        <span class="busy">{busy}</span>
      {:else if refreshing}
        <span class="busy">Updating libraries…</span>
      {/if}
      {#if detected.rekordbox_db}
        <button class="primary" onclick={importDb} disabled={busy !== ""} title={detected.rekordbox_db}>
          Import Rekordbox
        </button>
      {/if}
      {#if detected.engine_dj}
        <button class="primary" onclick={importEngine} disabled={busy !== ""} title={detected.engine_dj}>
          Import Engine DJ
        </button>
      {/if}
      {@render otherImports("Other…")}
    </div>
    {/if}
  </header>
  <UpdateBanner />
  <AfterUpdate />

  {#if error || notice}
    <div class="banner" class:error>
      <span>{error || notice}</span>
      <button onclick={() => ((error = ""), (notice = ""))} aria-label="Dismiss">×</button>
    </div>
  {/if}

  {#if view === "sync"}
    <div class="full"><SyncView onshowbackups={() => (view = "backups")} onsynced={refreshChanged} /></div>
  {:else if view === "cleanup"}
    <div class="full">
      <CleanupView onchanged={refreshChanged} onshowbackups={() => ((view = "backups"), (backupsSection = "tags"))} />
    </div>
  {:else if view === "backups"}
    <div class="full backups">
      <nav class="subtabs">
        <button class:on={backupsSection === "libraries"} onclick={() => (backupsSection = "libraries")}>Libraries</button>
        <button class:on={backupsSection === "tags"} onclick={() => (backupsSection = "tags")}>Tag changes</button>
      </nav>
      <div class="sub">
        {#if backupsSection === "libraries"}
          <BackupsView onrestored={refreshChanged} />
        {:else}
          <TagChanges onchanged={refreshChanged} />
        {/if}
      </div>
    </div>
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
        onselect={(s, p) => ((selectedSource = s), (selectedPlaylist = p))}
        onremove={remove}
        oncollapse={() => setCollapsed(true)}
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
      {#if sources.length === 0}
        <div class="welcome">
          <h2>Welcome to Krate</h2>
          <p>Import a DJ library to get started. Krate only reads your libraries; it never changes them.</p>
          <div class="welcome-actions">
            {#if detected.rekordbox_db}
              <button class="primary" onclick={importDb} disabled={busy !== ""} title={detected.rekordbox_db}>
                Import Rekordbox library
              </button>
            {/if}
            {#if detected.engine_dj}
              <button class="primary" onclick={importEngine} disabled={busy !== ""} title={detected.engine_dj}>
                Import Engine DJ library
              </button>
            {/if}
            {@render otherImports("Other…")}
          </div>
          {#if busy}<p class="hint">{busy}</p>{/if}
        </div>
      {:else}
        <TrackTable sourceId={selectedSource} playlistId={selectedPlaylist} {search} {revision} />
      {/if}
    </section>
  </div>
  {/if}
  <Player page={view} />
  <StatusBar />
</div>
{/if}

{#snippet otherImports(label: string)}
  <details class="menu">
    <summary class="secondary">{label}</summary>
    <div class="menu-items">
      <button onclick={importXml} disabled={busy !== ""}>Rekordbox XML file…</button>
      <button onclick={importEngineFolder} disabled={busy !== ""}>Engine Library folder…</button>
    </div>
  </details>
{/snippet}

<style>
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
    border-radius: 10px;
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
    font-weight: 600;
    border: none;
    border-radius: 6px;
    background: var(--accent);
    color: var(--accent-text);
    cursor: pointer;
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
  .tabs {
    display: flex;
    gap: 2px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 2px;
  }
  .tabs button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-size: 13px;
    padding: 4px 12px;
    border-radius: 5px;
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
  .full.backups {
    display: flex;
    flex-direction: column;
  }
  .subtabs {
    display: flex;
    gap: 2px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .subtabs button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-size: 13px;
    padding: 4px 12px;
    border-radius: 5px;
    cursor: pointer;
  }
  .subtabs button.on {
    background: var(--accent-bg);
    color: var(--text);
  }
  .sub {
    flex: 1;
    min-height: 0;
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
    border-radius: 6px;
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
  .busy {
    color: var(--muted);
    font-size: 13px;
  }
  .secondary {
    background: none;
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 13px;
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .secondary:disabled {
    opacity: 0.6;
  }
  .menu {
    position: relative;
  }
  .menu summary {
    list-style: none;
    display: block;
  }
  .menu summary::-webkit-details-marker {
    display: none;
  }
  .menu-items {
    position: absolute;
    right: 0;
    top: calc(100% + 4px);
    z-index: 10;
    min-width: 200px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 4px;
    box-shadow: 0 8px 24px var(--shadow);
    text-align: left;
  }
  .menu-items button {
    display: block;
    width: 100%;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    text-align: left;
    padding: 6px 10px;
    border-radius: 4px;
    cursor: pointer;
  }
  .menu-items button:hover {
    background: var(--hover);
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.6;
    cursor: progress;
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
