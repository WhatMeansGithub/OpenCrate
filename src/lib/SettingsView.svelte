<script lang="ts">
  // App settings.
  import { onMount } from "svelte";
  import { getSettings, setSettings, type FileBackupMode, type Settings } from "$lib/api";

  let settings: Settings | null = $state(null);
  let error = $state("");
  let saved = $state(false);

  onMount(async () => {
    try {
      settings = await getSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function setMode(mode: FileBackupMode) {
    if (!settings) return;
    settings = { ...settings, file_backup_mode: mode };
    saved = false;
    try {
      await setSettings(settings);
      saved = true;
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="settings">
  <h2>Settings</h2>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if settings}
    <section>
      <h3>Before changing audio files, back up…</h3>
      <label class="option">
        <input type="radio" name="mode" checked={settings.file_backup_mode === "tags"} onchange={() => setMode("tags")} />
        <span>
          <b>Tags and artwork only</b> <span class="tag">recommended</span>
          <span class="desc">
            Saves everything in the file except the audio itself (a few KB to a few MB per file). Undo restores the
            exact original file, byte for byte. M4A files are always copied in full, since their tags and audio are
            intertwined.
          </span>
        </span>
      </label>
      <label class="option">
        <input type="radio" name="mode" checked={settings.file_backup_mode === "full"} onchange={() => setMode("full")} />
        <span>
          <b>The entire file</b>
          <span class="desc">A complete copy of every file before it's changed. Uses as much space as the files themselves (often 10–70 MB each).</span>
        </span>
      </label>
      {#if saved}<p class="saved">Saved.</p>{/if}
    </section>
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .settings {
    padding: 16px 24px;
    max-width: 720px;
    font-size: 13px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 16px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 0 0 10px;
  }
  section {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 14px 16px;
  }
  .option {
    display: grid;
    grid-template-columns: 22px 1fr;
    gap: 6px;
    padding: 8px 0;
    cursor: pointer;
  }
  .desc {
    display: block;
    color: var(--muted);
    margin-top: 2px;
    line-height: 1.45;
  }
  .tag {
    background: var(--accent-bg);
    color: var(--text);
    border-radius: 9px;
    padding: 0 7px;
    font-size: 11px;
  }
  .saved {
    color: #8fe3a9;
    margin: 6px 0 0;
  }
  .muted {
    color: var(--muted);
  }
  .banner.error {
    background: #3a1d1d;
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 6px;
  }
</style>
