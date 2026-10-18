<script lang="ts">
  import { onMount } from "svelte";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import {
    detectRekordboxDb,
    importRekordboxDb,
    importRekordboxXml,
    listSources,
    removeSource,
    type ImportSummary,
    type Source,
  } from "$lib/api";
  import Sidebar from "$lib/Sidebar.svelte";
  import TrackTable from "$lib/TrackTable.svelte";

  let sources: Source[] = $state([]);
  let selectedSource: number | null = $state(null);
  let selectedPlaylist: number | null = $state(null);
  let searchInput = $state("");
  let search = $state("");
  let busy = $state("");
  let notice = $state("");
  let error = $state("");
  // Path of the local Rekordbox library, if one was found.
  let rekordboxDb: string | null = $state(null);

  // Debounce: only search once the user pauses typing for 150 ms.
  $effect(() => {
    const value = searchInput;
    const timer = setTimeout(() => (search = value.trim()), 150);
    return () => clearTimeout(timer);
  });

  async function refreshSources() {
    sources = await listSources();
    if (selectedSource !== null && !sources.some((s) => s.id === selectedSource)) {
      selectedSource = null;
      selectedPlaylist = null;
    }
  }

  onMount(() => {
    refreshSources().catch((e) => (error = String(e)));
    detectRekordboxDb()
      .then((p) => (rekordboxDb = p))
      .catch(() => {});
  });

  // Shared by both import buttons: run the import, then select the result.
  async function runImport(task: () => Promise<ImportSummary>) {
    error = "";
    notice = "";
    busy = "Importing…";
    try {
      const summary = await task();
      notice = `Imported ${summary.tracks.toLocaleString()} tracks and ${summary.playlists} playlists from ${summary.source.name}.`;
      await refreshSources();
      selectedSource = summary.source.id;
      selectedPlaylist = null;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
    }
  }

  const importDb = () => runImport(() => importRekordboxDb());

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
      await refreshSources();
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="app">
  <header>
    <h1>Krate</h1>
    <input
      class="search"
      type="search"
      placeholder="Search title, artist, album, genre, label…"
      bind:value={searchInput}
    />
    <div class="actions">
      {#if busy}
        <span class="busy">{busy}</span>
      {/if}
      {#if rekordboxDb}
        <button class="primary" onclick={importDb} disabled={busy !== ""} title={rekordboxDb}>
          Import Rekordbox
        </button>
      {/if}
      <button class="secondary" onclick={importXml} disabled={busy !== ""}>Import XML…</button>
    </div>
  </header>

  {#if error || notice}
    <div class="banner" class:error>
      <span>{error || notice}</span>
      <button onclick={() => ((error = ""), (notice = ""))} aria-label="Dismiss">×</button>
    </div>
  {/if}

  <div class="main">
    <Sidebar
      {sources}
      {selectedSource}
      {selectedPlaylist}
      onselect={(s, p) => ((selectedSource = s), (selectedPlaylist = p))}
      onremove={remove}
    />
    <section>
      {#if sources.length === 0}
        <div class="welcome">
          <h2>Welcome to Krate</h2>
          {#if rekordboxDb}
            <p>Found your Rekordbox library. Krate reads a copy of it and never changes the original.</p>
            <p class="hint">{rekordboxDb}</p>
            <div class="welcome-actions">
              <button class="primary" onclick={importDb} disabled={busy !== ""}>
                {busy || "Import Rekordbox library"}
              </button>
              <button class="secondary" onclick={importXml} disabled={busy !== ""}>Import XML instead…</button>
            </div>
          {:else}
            <p>Import a Rekordbox XML export to get started.</p>
            <p class="hint">In Rekordbox: File → Export Collection in xml format.</p>
            <button class="primary" onclick={importXml} disabled={busy !== ""}>
              {busy || "Import Rekordbox XML…"}
            </button>
          {/if}
        </div>
      {:else}
        <TrackTable sourceId={selectedSource} playlistId={selectedPlaylist} {search} />
      {/if}
    </section>
  </div>
</div>

<style>
  :global(:root) {
    --bg: #141416;
    --panel: #1b1b1e;
    --border: #2a2a2e;
    --text: #e4e4e7;
    --muted: #8b8b93;
    --stripe: #18181b;
    --hover: #26262a;
    --accent: #4f8cff;
    --accent-bg: #23365c;
    --danger: #ff6b6b;
    color-scheme: dark;
  }
  :global(body) {
    margin: 0;
    font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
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
    background: var(--panel);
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
  .primary {
    background: var(--accent);
    color: white;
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
    background: #1d3324;
    border-bottom: 1px solid var(--border);
  }
  .banner.error {
    background: #3a1d1d;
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
  .main > :global(nav) {
    border-right: 1px solid var(--border);
    background: var(--panel);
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
