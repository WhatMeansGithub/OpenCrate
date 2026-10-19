<script lang="ts">
  // App settings, grouped into categories in a sidebar. Add a category by
  // adding it to `categories` and a matching `{#if page === ...}` block.
  import { onMount } from "svelte";
  import { getSettings, setSettings, type FileBackupMode, type Settings, type Theme } from "$lib/api";
  import { applyTheme } from "$lib/theme";
  import { getVersion } from "@tauri-apps/api/app";
  import { checkForUpdates, updates } from "$lib/updates.svelte";
  import { initMixer, setMixerModel, view } from "$lib/player/playback.svelte";
  import type { EqControls, PlayerStart, WaveformStyle } from "$lib/api";
  import type { UpdateMode } from "$lib/api";

  let version = $state("");
  getVersion()
    .then((v) => (version = v))
    .catch(() => {});

  let settings = $state<Settings | null>(null);

  type Page = "general" | "appearance" | "player" | "tidy" | "about";
  const categories: { id: Page; name: string; hint: string }[] = [
    { id: "general", name: "General", hint: "Updates" },
    { id: "appearance", name: "Appearance", hint: "Theme, waveforms, album art" },
    { id: "player", name: "Player & mixer", hint: "Start-up, EQ, mixer model" },
    { id: "tidy", name: "Tidy & backups", hint: "Where changes go, file backups" },
    { id: "about", name: "About", hint: "Version, licence" },
  ];
  // Remember the last category (per viewer, a convenience only).
  let page = $state<Page>("general");
  try {
    const last = localStorage.getItem("krate-settings-page") as Page | null;
    if (last && categories.some((c) => c.id === last)) page = last;
  } catch {
    // Storage unavailable: start on General.
  }
  function open(p: Page) {
    page = p;
    try {
      localStorage.setItem("krate-settings-page", p);
    } catch {
      // Ignore.
    }
  }
  let error = $state("");
  let saved = $state(false);

  onMount(async () => {
    try {
      settings = await getSettings();
    } catch (e) {
      error = String(e);
    }
  });

  async function save(next: Settings) {
    settings = next;
    saved = false;
    try {
      await setSettings(next);
      saved = true;
    } catch (e) {
      error = String(e);
    }
  }
  const setMode = (mode: FileBackupMode) => settings && save({ ...settings, file_backup_mode: mode });
  const setWriteRekordbox = (on: boolean) => settings && save({ ...settings, write_rekordbox_db: on });
  const setWriteEngine = (on: boolean) => settings && save({ ...settings, write_engine_db: on });
  function setUpdateMode(mode: UpdateMode) {
    if (!settings) return;
    updates.mode = mode;
    save({ ...settings, update_mode: mode });
  }
  const unskip = () => settings && save({ ...settings, skipped_update: "" });
  const updateModes: [UpdateMode, string, string][] = [
    ["auto", "Install updates automatically", "Downloads new versions in the background and installs them when you quit Krate."],
    ["notify", "Tell me about updates", "Shows a banner when a new version is out; you decide when to install it."],
    ["off", "Don't check for updates", "Krate never looks for new versions. Use Check now to look yourself."],
  ];
  function setWaveformStyle(style: WaveformStyle) {
    if (!settings) return;
    view.waveformStyle = style;
    save({ ...settings, waveform_style: style });
  }
  const waveformStyles: [WaveformStyle, string, string][] = [
    ["blue", "Blue", "One colour, like Rekordbox's default."],
    ["triband", "Tri-band", "Bass (blue), mids (orange) and highs (white) layered, like Rekordbox's 3-band view."],
    ["rgb", "RGB", "Each moment coloured by its sound: red = bass, green = mids, blue = highs."],
  ];

  const playerStarts: [PlayerStart, string, string][] = [
    ["maximized", "Start maximized", "The player is open when Krate starts."],
    ["minimized", "Start minimized", "The player starts collapsed to one line; click Player to open it."],
    ["remember", "Remember the last state", "Starts the way you left it: open or minimized."],
  ];
  const setPlayerStart = (start: PlayerStart) => settings && save({ ...settings, player_start: start });
  function setMinimizeElsewhere(on: boolean) {
    if (!settings) return;
    view.minimizeElsewhere = on;
    save({ ...settings, player_minimize_elsewhere: on });
  }
  const eqControlKinds: [EqControls, string, string][] = [
    ["knobs", "Knobs", "Turn by dragging up or down (Shift for fine steps) or scrolling; double-click resets."],
    ["buttons", "Kill buttons", "One button per band that cuts it fully (or as far as the mixer's EQ goes)."],
  ];
  function setEqControls(kind: EqControls) {
    if (!settings) return;
    view.eqControls = kind;
    save({ ...settings, eq_controls: kind });
  }
  function chooseMixer(id: string) {
    if (!settings) return;
    setMixerModel(id);
    save({ ...settings, mixer_model: id });
  }
  onMount(() => {
    if (view.models.length === 0) initMixer();
  });

  function setShowArtwork(on: boolean) {
    if (!settings) return;
    view.showArtwork = on;
    save({ ...settings, show_artwork: on });
  }

  function setTheme(theme: Theme) {
    if (!settings) return;
    applyTheme(theme);
    save({ ...settings, theme });
  }

  // Each theme's name and preview colours: background, panel, accent, text.
  const themes: { id: Theme; name: string; colors: [string, string, string, string] }[] = [
    { id: "dark", name: "Dark", colors: ["#0f0f12", "#1c1c21", "#4f8cff", "#ececf0"] },
    { id: "light", name: "Light", colors: ["#f1f1f4", "#ffffff", "#2f6fe4", "#18181b"] },
    { id: "gray", name: "Gray", colors: ["#34363a", "#26282b", "#7aa7ff", "#eceef1"] },
    { id: "contrast", name: "High contrast", colors: ["#000000", "#000000", "#ffd400", "#ffffff"] },
    { id: "winamp", name: "Classic Winamp", colors: ["#000000", "#292937", "#d8b048", "#00ff00"] },
  ];
</script>

<div class="settings">
  <nav class="cats" aria-label="Settings categories">
    <h2>Settings</h2>
    {#each categories as c (c.id)}
      <button class:on={page === c.id} onclick={() => open(c.id)} aria-current={page === c.id ? "page" : undefined}>
        <span class="cname">{c.name}</span>
        <span class="chint">{c.hint}</span>
      </button>
    {/each}
  </nav>

  <div class="content">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if !settings}
      {#if !error}<p class="muted">Loading…</p>{/if}
    {:else if page === "general"}
      <h3>Updates</h3>
      <section>
        {#each updateModes as [mode, title, desc] (mode)}
          <label class="option">
            <input type="radio" name="update-mode" checked={settings.update_mode === mode} onchange={() => setUpdateMode(mode)} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
        <div class="update-row">
          <span class="muted">This is Krate {version || "…"}.</span>
          <button class="secondary" onclick={() => checkForUpdates(true)} disabled={updates.state === "checking" || updates.state === "downloading"}>
            {updates.state === "checking" ? "Checking…" : "Check now"}
          </button>
          {#if updates.message}<span>{updates.message}</span>{/if}
          {#if settings.skipped_update}
            <span class="muted">Skipped version {settings.skipped_update}.</span>
            <button class="link" onclick={unskip}>Offer it again</button>
          {/if}
        </div>
      </section>
    {:else if page === "appearance"}
      <h3>Theme</h3>
      <section>
        <div class="themes">
          {#each themes as t (t.id)}
            <button class="theme" class:on={settings.theme === t.id} onclick={() => setTheme(t.id)} aria-pressed={settings.theme === t.id}>
              <span class="swatch" style="background: {t.colors[0]}; border-color: {t.colors[2]}">
                <span class="side" style="background: {t.colors[1]}"></span>
                <span class="lines">
                  <span style="background: {t.colors[3]}"></span>
                  <span style="background: {t.colors[3]}; opacity: 0.6"></span>
                  <span style="background: {t.colors[2]}"></span>
                </span>
              </span>
              <span class="tname">{t.name}</span>
            </button>
          {/each}
        </div>
      </section>
      <h3>Deck waveforms</h3>
      <section>
        {#each waveformStyles as [style, title, desc] (style)}
          <label class="option">
            <input type="radio" name="waveform-style" checked={settings.waveform_style === style} onchange={() => setWaveformStyle(style)} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
      </section>
      <h3>Album art</h3>
      <section>
        <label class="option">
          <input type="checkbox" checked={settings.show_artwork} onchange={(e) => setShowArtwork(e.currentTarget.checked)} />
          <span>
            <b>Show album art</b>
            <span class="desc">A cover column in the track list and the cover next to each deck's title. Turn it off for a plainer list; Krate then doesn't read covers for the list at all.</span>
          </span>
        </label>
      </section>
    {:else if page === "player"}
      <h3>When Krate starts</h3>
      <section>
        {#each playerStarts as [start, title, desc] (start)}
          <label class="option">
            <input type="radio" name="player-start" checked={settings.player_start === start} onchange={() => setPlayerStart(start)} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
        <label class="option">
          <input type="checkbox" checked={settings.player_minimize_elsewhere} onchange={(e) => setMinimizeElsewhere(e.currentTarget.checked)} />
          <span>
            <b>Minimize on other screens</b>
            <span class="desc">Collapses the player while Sync, Tidy, Backups or Settings is open, and opens it again back in the library. Music keeps playing.</span>
          </span>
        </label>
      </section>
      <h3>EQ controls</h3>
      <section>
        {#each eqControlKinds as [kind, title, desc] (kind)}
          <label class="option">
            <input type="radio" name="eq-controls" checked={settings.eq_controls === kind} onchange={() => setEqControls(kind)} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
      </section>
      <h3>Mixer EQ</h3>
      <section>
        <p class="desc first">
          The decks' EQ copies this mixer's bands, crossover points and cut/boost range, so a mix you prepare here sounds
          close to how it will on that mixer. Switching resets the EQ knobs.
        </p>
        {#each view.models as m (m.id)}
          <label class="option">
            <input type="radio" name="mixer-model" checked={settings.mixer_model === m.id} onchange={() => chooseMixer(m.id)} />
            <span>
              <b>{m.name}</b>
              <span class="tag">{m.bands.length}-band</span>
              <span class="desc">{m.note}</span>
            </span>
          </label>
        {/each}
      </section>
    {:else if page === "tidy"}
      <h3>Where Tidy writes its changes</h3>
      <section>
        <p class="desc first">Audio files are always changed (each backed up first). Also update:</p>
        <label class="option">
          <input type="checkbox" checked={settings.write_rekordbox_db} onchange={(e) => setWriteRekordbox(e.currentTarget.checked)} />
          <span>
            <b>Write Tidy's changes into Rekordbox's library</b>
            <span class="desc">
              Changes appear in Rekordbox straight away, without “Reload Tag”. Krate backs up Rekordbox's database first
              (restore it from Backups at any time), and Rekordbox must be closed while applying. Turn this off to only
              change the audio files and use Rekordbox's “Reload Tag” yourself.
            </span>
          </span>
        </label>
        <label class="option">
          <input type="checkbox" checked={settings.write_engine_db} onchange={(e) => setWriteEngine(e.currentTarget.checked)} />
          <span>
            <b>Keep Engine DJ's library in step</b>
            <span class="desc">Engine DJ doesn't re-read tags by itself, so Krate updates its library too (backed up first). Engine DJ must be closed while applying.</span>
          </span>
        </label>
      </section>
      <h3>Before changing audio files, back up…</h3>
      <section>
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
      </section>
    {:else if page === "about"}
      <h3>About Krate</h3>
      <section>
        <p class="first"><b>Krate {version}</b> – DJ library manager for Rekordbox and Engine DJ.</p>
        <p class="desc">
          Free software under the GNU General Public License v3.0. The user manual is on the downloads page:
          github.com/WhatMeansGithub/krate-releases
        </p>
      </section>
    {/if}
    {#if saved}<p class="saved">Saved.</p>{/if}
  </div>
</div>

<style>
  /* Sidebar of categories; the content scrolls on its own. */
  .settings {
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
    font-size: 13px;
  }
  .cats {
    background: var(--panel);
    border-right: 1px solid var(--border);
    padding: 14px 10px;
    overflow-y: auto;
  }
  .cats h2 {
    font-size: 15px;
    margin: 0 8px 12px;
  }
  .cats button {
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    padding: 7px 10px;
    border-radius: 6px;
    cursor: pointer;
    margin-bottom: 2px;
  }
  .cats button:hover {
    background: var(--hover);
  }
  .cats button.on {
    background: var(--accent-bg);
  }
  .cname {
    display: block;
    font-weight: 600;
  }
  .chint {
    display: block;
    color: var(--muted);
    font-size: 11px;
    margin-top: 1px;
  }
  .content {
    overflow-y: auto;
    min-height: 0;
    padding: 18px 28px 28px;
  }
  .content > * {
    max-width: 720px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 18px 0 8px;
  }
  h3:first-of-type {
    margin-top: 0;
  }
  .first {
    margin-top: 0;
  }
  .themes {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  .theme {
    background: none;
    border: 2px solid transparent;
    border-radius: 8px;
    padding: 6px;
    color: var(--text);
    font: inherit;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }
  .theme.on {
    border-color: var(--accent);
  }
  .swatch {
    display: flex;
    width: 104px;
    height: 64px;
    border-radius: 5px;
    border: 1px solid;
    overflow: hidden;
  }
  .side {
    width: 30%;
  }
  .lines {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 8px;
  }
  .lines span {
    height: 5px;
    border-radius: 2px;
  }
  .lines span:nth-child(2) {
    width: 70%;
  }
  .lines span:nth-child(3) {
    width: 45%;
  }
  .update-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    margin-top: 8px;
  }
  .secondary {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 4px 10px;
    font: inherit;
    cursor: pointer;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
  }
  .muted {
    color: var(--muted);
  }
  .tname {
    font-size: 12px;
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
    color: var(--ok);
    margin: 6px 0 0;
  }
  .muted {
    color: var(--muted);
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 6px;
  }
</style>
