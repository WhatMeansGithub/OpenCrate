<script lang="ts">
  // App settings in a sidebar of pages: the core ones here, plus the pages
  // that the active features provide (their `feature.ts`).
  import { onMount, type Component } from "svelte";
  import "$lib/settings.css";
  import { dataLocation, getSettings, ignoredLibraries, moveData, setSettings, unignoreLibrary, useStandardDataFolder, type DataLocation, type FoundLibrary, type ListWavePlace, type ListWaveShape, type Settings, type EngineProfileStyle, type Theme, type UpdateMode, type VersionPrefer, type WaveformStyle } from "$lib/api";
  import { ask, open as pickFolder } from "@tauri-apps/plugin-dialog";
  import { listen } from "@tauri-apps/api/event";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { applyAccent, applyTheme } from "$lib/theme";
  import { getVersion } from "@tauri-apps/api/app";
  import { checkForUpdates, updates } from "$lib/updates.svelte";
  import { ui } from "$lib/ui.svelte";
  import WhatsNew from "$lib/whatsnew/WhatsNew.svelte";
  import ArtworkCache from "$lib/ArtworkCache.svelte";
  import AppIconDialog from "$lib/AppIconDialog.svelte";
  import { appIcons } from "$lib/appIcons";
  import ModulesSettings from "$lib/modules/ModulesSettings.svelte";
  import { logTail, openLogFolder } from "$lib/logging";
  import { changesFor } from "$lib/whatsnew/changelog";
  import { ROW_DEFAULT, ROW_MAX, ROW_MIN, rowVars } from "$lib/features/library/rows";
  import MiniWave from "$lib/features/library/MiniWave.svelte";
  import { activeFeatures } from "$lib/features/state.svelte";
  import type { SettingsPageProps } from "$lib/features/types";

  // Where OpenCrate keeps its own data.
  let where: DataLocation | null = $state(null);
  let moving = $state("");
  let movedNote = $state("");
  let needsRestart = $state(false);
  onMount(() => {
    dataLocation()
      .then((l) => (where = l))
      .catch(() => {});
    const stop = listen<{ stage: string; done: number; total: number }>("data-move-progress", (e) => {
      const { stage, done, total } = e.payload;
      moving = `${stage}… ${total ? Math.round((100 * done) / total) : 100}%`;
    });
    return () => void stop.then((f) => f());
  });
  function setImportFolder(folder: string) {
    if (settings) save({ ...settings, import_folder: folder });
  }
  async function changeImportFolder() {
    const picked = await pickFolder({ title: "Choose where music from USB sticks is copied", directory: true });
    if (typeof picked === "string") setImportFolder(picked);
  }
  async function changeDataFolder() {
    const picked = await pickFolder({ title: "Choose an empty folder for OpenCrate's data", directory: true });
    if (typeof picked !== "string") return;
    const ok = await ask(
      `OpenCrate will copy its library, backups and modules to:\n\n${picked}\n\nThe copy is checked, and then used after you restart OpenCrate. The current folder isn't changed or deleted; you can delete it yourself once you're happy. Your music and your DJ libraries aren't touched.`,
      { title: "Move OpenCrate's data?", kind: "warning", okLabel: "Copy and switch" },
    );
    if (!ok) return;
    moving = "Copying…";
    movedNote = "";
    try {
      movedNote = await moveData(picked);
      needsRestart = true;
    } catch (e) {
      movedNote = `Nothing was changed: ${e}`;
    } finally {
      moving = "";
    }
  }
  async function useStandardFolder() {
    const ok = await ask(
      `OpenCrate will use its standard folder again after you restart:\n\n${where?.standard}\n\nThat folder holds your data as it was when you moved it away. Changes made since then stay in ${where?.folder}.`,
      { title: "Use the standard folder?", kind: "warning", okLabel: "Use it" },
    );
    if (!ok) return;
    try {
      await useStandardDataFolder();
      needsRestart = true;
      movedNote = "The standard folder is used from the next start.";
    } catch (e) {
      movedNote = `Not changed: ${e}`;
    }
  }

  let version = $state("");
  let showChanges = $state(false);
  let logNote = $state("");
  async function copyLog() {
    try {
      await navigator.clipboard.writeText(await logTail());
      logNote = "Copied. Paste it into your bug report.";
    } catch (e) {
      logNote = `Couldn't copy the log: ${e}`;
    }
  }
  getVersion()
    .then((v) => (version = v))
    .catch(() => {});

  let settings = $state<Settings | null>(null);

  interface Page {
    id: string;
    name: string;
    hint: string;
    order: number;
    component?: Component<SettingsPageProps>;
  }
  const core: Page[] = [
    { id: "general", name: "General", hint: "Updates, data folder, DJ libraries", order: 10 },
    { id: "appearance", name: "Appearance", hint: "Theme, app icon, list size, album art cache", order: 20 },
    { id: "modules", name: "Modules", hint: "Optional downloads", order: 80 },
    { id: "about", name: "About", hint: "Version, licence, log", order: 90 },
  ];
  const pages = $derived(
    [...core, ...activeFeatures().flatMap((f) => f.settingsPages ?? [])].sort((a, b) => a.order - b.order),
  );
  const current = $derived(pages.find((p) => p.id === page) ?? pages[0]);

  // Remember the last page (per viewer, a convenience only).
  let page = $state("general");
  try {
    page = localStorage.getItem("krate-settings-page") ?? "general";
  } catch {
    // Storage unavailable: start on General.
  }
  function open(id: string) {
    page = id;
    try {
      localStorage.setItem("krate-settings-page", id);
    } catch {
      // Ignore.
    }
  }
  let error = $state("");
  let saved = $state(false);

  // Libraries the user chose not to be asked about at startup.
  let ignored: FoundLibrary[] = $state([]);
  async function unignore(l: FoundLibrary) {
    try {
      await unignoreLibrary(l.path);
      ignored = ignored.filter((i) => i.path !== l.path);
    } catch (e) {
      error = String(e);
    }
  }

  onMount(async () => {
    ignoredLibraries()
      .then((l) => (ignored = l))
      .catch(() => {});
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
  function setUpdateMode(mode: UpdateMode) {
    if (!settings) return;
    updates.mode = mode;
    save({ ...settings, update_mode: mode });
  }
  const unskip = () => settings && save({ ...settings, skipped_update: "" });
  const updateModes: [UpdateMode, string, string][] = [
    ["auto", "Install updates automatically", "Downloads new versions in the background and installs them when you quit OpenCrate."],
    ["notify", "Tell me about updates", "Shows a banner when a new version is out; you decide when to install it."],
    ["off", "Don't check for updates", "OpenCrate never looks for new versions. Use Check now to look yourself."],
  ];

  // Track list size: the list follows the slider live; saved on release.
  function saveRowHeight(h: number) {
    if (!settings) return;
    ui.rowHeight = h;
    save({ ...settings, row_height: h });
  }
  const sampleRows = [
    { title: "Laguna", artist: "Deepcast", bpm: "122.0", key: "8A", time: "6:41", hue: 200 },
    { title: "10AM V6 Pre-master", artist: "Unknown Artist", bpm: "134.0", key: "11B", time: "5:58", hue: 30 },
    { title: "Night Drive (Extended Mix)", artist: "Someone & Another", bpm: "124.0", key: "5A", time: "7:12", hue: 300 },
    { title: "Warehouse Tool", artist: "Label Artist", bpm: "128.0", key: "2A", time: "6:05", hue: 120 },
  ];
  // Track list waveforms: the sample rows show the choice at once.
  function setListWave(patch: Partial<{ place: ListWavePlace; style: WaveformStyle; shape: ListWaveShape }>) {
    if (!settings) return;
    ui.listWave = { ...ui.listWave, ...patch };
    save({ ...settings, list_wave_place: ui.listWave.place, list_wave_style: ui.listWave.style, list_wave_shape: ui.listWave.shape });
  }
  function setEngineStyle(style: EngineProfileStyle) {
    if (!settings) return;
    ui.engineStyle = style;
    save({ ...settings, engine_profile_style: style });
  }
  const engineStyles: [EngineProfileStyle, string, string][] = [
    ["own", "OpenCrate", "The same look as the Rekordbox settings."],
    ["engine", "Engine DJ", "Copies Engine DJ's own preferences window: flat cells with the chosen one underlined."],
  ];
  const listWavePlaces: [ListWavePlace, string, string][] = [
    ["behind", "Behind the title", "A faint waveform fills the title cell."],
    ["column", "In its own column", "A separate Waveform column (move or resize it like the others; right-click the headers to hide it)."],
  ];
  const listWaveStyles: [WaveformStyle, string, string][] = [
    ["blue", "Blue", "One colour."],
    ["triband", "Tri-band", "Bass, mids and highs layered in blue, orange and white."],
    ["rgb", "RGB", "Red = bass, green = mids, blue = highs. Needs the track's frequency analysis; tracks without it stay blue."],
  ];
  const listWaveShapes: [ListWaveShape, string, string][] = [
    ["full", "Full", "Mirrored around the middle."],
    ["half", "Half", "One side only, rising from the bottom."],
  ];
  // A made-up track: three bands, loud drop in the middle.
  const sampleBands = (() => {
    const n = 200;
    const low: number[] = [];
    const mid: number[] = [];
    const high: number[] = [];
    for (let i = 0; i < n; i++) {
      const section = i < 30 ? 0.35 : i < 80 ? 0.8 : i < 110 ? 0.3 : i < 170 ? 1 : 0.5;
      const wobble = 0.8 + 0.2 * Math.sin(i * 1.7);
      low.push(255 * section * wobble * (i % 8 < 5 ? 1 : 0.6));
      mid.push(255 * section * 0.7 * (0.7 + 0.3 * Math.sin(i * 0.9 + 1)));
      high.push(255 * section * 0.45 * (0.6 + 0.4 * Math.sin(i * 2.3)));
    }
    return { heights: low.map((l, i) => Math.max(l, mid[i], high[i])), bands: [...low, ...mid, ...high] };
  })();
  function setShowArtwork(on: boolean) {
    if (!settings) return;
    ui.showArtwork = on;
    save({ ...settings, show_artwork: on });
  }
  // The app icon: the preview opens a window with all the choices.
  let iconDialog = $state(false);
  const iconName = $derived(appIcons.find((i) => i.id === settings?.app_icon)?.name ?? "");
  function setAppIcon(id: string) {
    if (!settings) return;
    iconDialog = false;
    save({ ...settings, app_icon: id });
  }
  function setTheme(theme: Theme) {
    if (!settings) return;
    applyTheme(theme);
    save({ ...settings, theme });
  }
  // The accent colour: changes show while the colour is dragged, saved when let go.
  const accentChoices = ["#4f8cff", "#8b5cf6", "#ec4899", "#ef4444", "#f59e0b", "#22c55e", "#14b8a6"];
  function previewAccent(hex: string) {
    applyAccent(hex);
  }
  function setAccent(hex: string) {
    if (!settings) return;
    applyAccent(hex);
    save({ ...settings, accent: hex });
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
    {#each pages as c (c.id)}
      <button class:on={current?.id === c.id} onclick={() => open(c.id)} aria-current={current?.id === c.id ? "page" : undefined}>
        <span class="cname">{c.name}</span>
        <span class="chint">{c.hint}</span>
      </button>
    {/each}
  </nav>

  <div class="content settings-content">
    {#if error}<p class="banner error">{error}</p>{/if}
    {#if !settings}
      {#if !error}<p class="muted">Loading…</p>{/if}
    {:else if current?.component}
      <current.component {settings} {save} />
    {:else if current?.id === "general"}
      <h3>Updates</h3>
      <section>
        {#each updateModes as [mode, title, desc] (mode)}
          <label class="option">
            <input type="radio" name="update-mode" checked={settings.update_mode === mode} onchange={() => setUpdateMode(mode)} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
        <div class="update-row">
          <span class="muted">This is OpenCrate {version || "…"}.</span>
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
      <h3>OpenCrate's data</h3>
      <section>
        <p class="desc first">
          Where OpenCrate keeps its own data: its library (OpenCrate's playlists and analyses, the lists of your DJ libraries),
          the backups it makes before changing your DJ libraries, and downloaded modules. Your music files and your DJ apps'
          libraries stay where they are. A bigger or external drive is a good place for the backups.
        </p>
        {#if where}
          <p class="desc"><b>{where.custom ? "Your folder" : "Standard folder"}:</b> <span class="muted small">{where.folder}</span></p>
          {#if where.problem}<p class="banner error">{where.problem}</p>{/if}
        {/if}
        <div class="update-row">
          <button class="secondary" onclick={changeDataFolder} disabled={moving !== "" || !!where?.problem}>Change folder…</button>
          {#if where?.custom && !where.problem}
            <button class="secondary" onclick={useStandardFolder} disabled={moving !== ""}>Use the standard folder</button>
          {/if}
          {#if moving}<span>{moving}</span>{/if}
          {#if movedNote}<span>{movedNote}</span>{/if}
          {#if needsRestart}<button class="secondary" onclick={() => relaunch()}>Restart OpenCrate now</button>{/if}
        </div>
      </section>
      <h3>Music from USB sticks</h3>
      <section>
        <p class="desc first">
          When you add tracks from a USB stick to one of OpenCrate's playlists, the audio files are copied into this folder, so they
          stay with you when the stick is unplugged. Music that is already on this computer is never copied or moved: it stays where it is.
        </p>
        <p class="desc"><b>{settings.import_folder ? "Your folder" : "Default folder"}:</b> <span class="muted small">{settings.import_folder || "OpenCrate, inside your Music folder"}</span></p>
        <div class="update-row">
          <button class="secondary" onclick={changeImportFolder}>Change folder…</button>
          {#if settings.import_folder}<button class="secondary" onclick={() => setImportFolder("")}>Use the default folder</button>{/if}
        </div>
      </section>
      <h3>Cues, grids and track info</h3>
      <section>
        <p class="desc first">
          Rekordbox, Engine DJ and every stick can each hold their own cues, loops and beatgrid for the same song. OpenCrate keeps all of
          them (nothing is thrown away) and uses the one you choose here. Only data that belongs to the very same song is ever used; if
          the library you prefer has nothing for a song, OpenCrate's own is used. You can change this per song later.
        </p>
        <div class="choices">
          <label>Cues and loops
            <select value={settings.versions_cues} onchange={(e) => save({ ...settings!, versions_cues: e.currentTarget.value as VersionPrefer })}>
              <option value="rekordbox">Use Rekordbox's</option>
              <option value="engine">Use Engine DJ's</option>
              <option value="own">None: I make my own in OpenCrate</option>
            </select>
          </label>
          <label>Beatgrids
            <select value={settings.versions_grid} onchange={(e) => save({ ...settings!, versions_grid: e.currentTarget.value as VersionPrefer })}>
              <option value="rekordbox">Use Rekordbox's when there is one</option>
              <option value="engine">Use Engine DJ's when there is one</option>
              <option value="own">OpenCrate analyses the grid</option>
            </select>
          </label>
          <label>When a song has both
            <select value={settings.versions_place} onchange={(e) => save({ ...settings!, versions_place: e.currentTarget.value as "stick" | "computer" })}>
              <option value="stick">Use the version from the stick</option>
              <option value="computer">Use the version on this computer</option>
            </select>
          </label>
          <label>Merging duplicate songs keeps
            <select value={settings.versions_merge} onchange={(e) => save({ ...settings!, versions_merge: e.currentTarget.value as VersionPrefer })}>
              <option value="rekordbox">Rekordbox's data</option>
              <option value="engine">Engine DJ's data</option>
              <option value="own">OpenCrate's data</option>
            </select>
          </label>
        </div>
      </section>
      <h3>DJ libraries</h3>
      <section>
        <p class="desc first">
          When OpenCrate starts, it looks for DJ libraries on this computer that aren't in OpenCrate yet and offers to add them.
          Libraries already in OpenCrate are kept up to date automatically.
        </p>
        {#if ignored.length}
          <p class="desc">You chose not to be asked about these:</p>
          <ul class="ignored">
            {#each ignored as l (l.path)}
              <li>
                <span><b>{l.name}</b> <span class="muted small" title={l.path}>{l.path}</span></span>
                <button class="link" onclick={() => unignore(l)}>Ask again</button>
              </li>
            {/each}
          </ul>
          <p class="desc">OpenCrate offers a library again the next time it starts.</p>
        {/if}
      </section>
      <h3>Setup</h3>
      <section>
        <p class="desc">The short walk-through from the first start: libraries, safety, analysis, conversion and track list size.</p>
        <button class="secondary" onclick={() => window.dispatchEvent(new Event("krate:run-setup"))}>Run setup again</button>
      </section>
    {:else if current?.id === "appearance"}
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
      <h3>Accent colour</h3>
      <section>
        <div class="accent">
          <input
            type="color"
            aria-label="Accent colour"
            value={settings.accent || "#4f8cff"}
            oninput={(e) => previewAccent(e.currentTarget.value)}
            onchange={(e) => setAccent(e.currentTarget.value)}
          />
          {#each accentChoices as c (c)}
            <button class="dot" class:on={settings.accent === c} style="background: {c}" title={c} aria-label="Use {c}" onclick={() => setAccent(c)}></button>
          {/each}
          <button class="link" onclick={() => setAccent("")} disabled={!settings.accent}>Use the theme's colour</button>
        </div>
        <p class="desc">Colours the highlight of the chosen tab, buttons and selections. Click the square for a colour wheel.</p>
      </section>
      <h3>App icon</h3>
      <section>
        <button class="icon-preview" onclick={() => (iconDialog = true)} aria-label="Change the app icon: now {iconName}">
          <img src="/app-icons/{settings?.app_icon ?? 'default'}.png" alt="" width="64" height="64" />
          <span>{iconName}</span>
        </button>
        <p class="desc">Click the icon to see all the choices. It shows in the Dock (macOS) or on the taskbar (Windows) while OpenCrate is open.</p>
      </section>
      {#if iconDialog && settings}
        <AppIconDialog current={settings.app_icon} onpick={setAppIcon} onclose={() => (iconDialog = false)} />
      {/if}
      <h3>Track list size</h3>
      <section>
        <div class="sizer">
          <span class="muted small">Smaller</span>
          <input
            type="range"
            min={ROW_MIN}
            max={ROW_MAX}
            step="1"
            value={ui.rowHeight}
            oninput={(e) => (ui.rowHeight = +e.currentTarget.value)}
            onchange={(e) => saveRowHeight(+e.currentTarget.value)}
            aria-label="Track list row height"
          />
          <span class="muted small">Larger</span>
          <button class="reset" disabled={ui.rowHeight === ROW_DEFAULT} onclick={() => saveRowHeight(ROW_DEFAULT)}>Reset</button>
        </div>
        <div class="preview" style={rowVars(ui.rowHeight)} aria-hidden="true">
          {#each sampleRows as r, i (r.title)}
            <div class="prow" class:odd={i % 2 === 1}>
              <span class="part" style={ui.showArtwork ? `background: hsl(${r.hue} 45% 45%)` : "width: 0"}></span>
              <span class="ptitle">{r.title}</span>
              <span class="pmuted">{r.artist}</span>
              <span class="pnum">{r.bpm}</span>
              <span class="pnum">{r.key}</span>
              <span class="pnum">{r.time}</span>
            </div>
          {/each}
        </div>
        <p class="desc">{ui.rowHeight} px per track: about {Math.floor(800 / ui.rowHeight)} tracks in 800 px of list.</p>
      </section>
      <h3>Track list waveforms</h3>
      <section>
        <div class="preview" style={rowVars(ui.rowHeight)} aria-hidden="true">
          {#each sampleRows.slice(0, 3) as r, i (r.title)}
            <div class="prow wrow" class:odd={i % 2 === 1}>
              <span class="ptitle titled-sample">
                {#if ui.listWave.place === "behind"}
                  <MiniWave heights={sampleBands.heights} bands={sampleBands.bands} style={ui.listWave.style} shape={ui.listWave.shape} faint />
                {/if}
                <span class="plabel">{r.title}</span>
              </span>
              <span class="pmuted">{r.artist}</span>
              {#if ui.listWave.place === "column"}
                <span class="pwave">
                  <MiniWave heights={sampleBands.heights} bands={sampleBands.bands} style={ui.listWave.style} shape={ui.listWave.shape} />
                </span>
              {/if}
              <span class="pnum">{r.bpm}</span>
              <span class="pnum">{r.time}</span>
            </div>
          {/each}
        </div>
        <h4>Where</h4>
        {#each listWavePlaces as [id, title, desc] (id)}
          <label class="option">
            <input type="radio" name="list-wave-place" checked={ui.listWave.place === id} onchange={() => setListWave({ place: id })} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
        <h4>Colours</h4>
        {#each listWaveStyles as [id, title, desc] (id)}
          <label class="option">
            <input type="radio" name="list-wave-style" checked={ui.listWave.style === id} onchange={() => setListWave({ style: id })} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
        <h4>Shape</h4>
        {#each listWaveShapes as [id, title, desc] (id)}
          <label class="option">
            <input type="radio" name="list-wave-shape" checked={ui.listWave.shape === id} onchange={() => setListWave({ shape: id })} />
            <span><b>{title}</b><span class="desc">{desc}</span></span>
          </label>
        {/each}
      </section>
      <h3>Engine DJ profile settings</h3>
      <section>
        <p class="desc first">How Sync → Player Preferences shows an Engine DJ profile.</p>
        {#each engineStyles as [id, title, desc] (id)}
          <label class="option">
            <input type="radio" name="engine-style" checked={ui.engineStyle === id} onchange={() => setEngineStyle(id)} />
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
            <span class="desc">A cover column in the track list and the cover next to each deck's title. Turn it off for a plainer list; OpenCrate then doesn't read covers for the list at all.</span>
          </span>
        </label>
        <ArtworkCache />
      </section>
    {:else if current?.id === "modules"}
      <h3>Modules</h3>
      <ModulesSettings />
    {:else if current?.id === "about"}
      <h3>About OpenCrate</h3>
      <section>
        <p class="first"><b>OpenCrate {version}</b> – DJ library manager for Rekordbox and Engine DJ.</p>
        <p class="desc">
          Free software under the GNU General Public License v3.0. The user manual is on the downloads page:
          github.com/WhatMeansGithub/OpenCrate-releases
        </p>
        <button class="reset" onclick={() => (showChanges = true)}>What's new in this version</button>
      </section>
      <h3>Reporting a problem</h3>
      <section>
        <p class="desc first">
          OpenCrate keeps a log of what it did (imports, syncs, saves, backups) and of any errors. It holds file paths but no
          passwords. Copy it into a bug report so problems can be traced.
        </p>
        <div class="row">
          <button class="reset" onclick={copyLog}>Copy log</button>
          <button class="reset" onclick={() => openLogFolder().catch((e) => (logNote = String(e)))}>Show log file</button>
          {#if logNote}<span class="desc">{logNote}</span>{/if}
        </div>
      </section>
      {#if showChanges}
        <WhatsNew {version} notes={changesFor(version)} onclose={() => (showChanges = false)} />
      {/if}
    {/if}
    {#if saved}<p class="saved">Saved.</p>{/if}
  </div>
</div>

<style>
  .choices {
    display: grid;
    gap: 10px;
    max-width: 460px;
  }
  .choices label {
    display: grid;
    gap: 4px;
    font-size: 13px;
  }
  .row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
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
    border-radius: 3px;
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
  .ignored {
    list-style: none;
    padding: 0;
    margin: 6px 0;
  }
  .ignored li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--border);
  }
  .ignored li > span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .accent {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .accent input[type="color"] {
    width: 40px;
    height: 28px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: none;
    cursor: pointer;
  }
  .accent .dot {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 2px solid var(--border);
    padding: 0;
    cursor: pointer;
  }
  .accent .dot.on {
    border-color: var(--text);
  }
</style>
