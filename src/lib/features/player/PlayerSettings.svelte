<script lang="ts">
  // Settings → Player & mixer.
  import type { EqControls, PlayerLayout, PlayerStart, WaveformStyle } from "$lib/api";
  import { ui } from "$lib/ui.svelte";
  import type { SettingsPageProps } from "$lib/features/types";
  import { applyPlaybackSettings, changeLayout, deckCount, decks, fps, setMixerModel, setShowFps, view } from "./playback.svelte";

  let { settings, save }: SettingsPageProps = $props();

  const playerStarts: [PlayerStart, string, string][] = [
    ["maximized", "Start maximized", "The player is open when OpenCrate starts."],
    ["minimized", "Start minimized", "The player starts collapsed to one line; click Player to open it."],
    ["remember", "Remember the last state", "Starts the way you left it: open or minimized."],
  ];
  const waveformStyles: [WaveformStyle, string, string][] = [
    ["blue", "Blue", "One colour, like Rekordbox's default."],
    ["triband", "Tri-band", "Bass (blue), mids (orange) and highs (white) layered, like Rekordbox's 3-band view."],
    ["rgb", "RGB", "Each moment coloured by its sound: red = bass, green = mids, blue = highs."],
  ];
  const eqControlKinds: [EqControls, string, string][] = [
    ["knobs", "Knobs", "Turn by dragging up or down (Shift for fine steps) or scrolling; double-click resets."],
    ["buttons", "Kill buttons", "One button per band that cuts it fully (or as far as the mixer's EQ goes)."],
  ];

  const layouts: [PlayerLayout, string, string][] = [
    ["single", "1 deck", "One deck with the full waveform, hot cues and scratching."],
    ["double", "2 decks", "Two decks either side of a mixer, their waveforms stacked."],
    ["quad", "4 decks", "Two by two around the mixer: A and C on the left, B and D on the right."],
  ];
  // Bumped when a choice is turned down, so the radios show the old one again.
  let refused = $state(0);
  async function setDecks(player_layout: PlayerLayout) {
    if (!(await changeLayout(player_layout))) return void refused++;
    ui.deckCount = deckCount();
    save({ ...settings, player_layout });
  }
  function setPerformance(on: boolean) {
    ui.performance = on;
    save({ ...settings, player_performance: on });
  }
  function setMinimizeElsewhere(on: boolean) {
    view.minimizeElsewhere = on;
    save({ ...settings, player_minimize_elsewhere: on });
  }
  function setWaveformStyle(style: WaveformStyle) {
    view.waveformStyle = style;
    save({ ...settings, waveform_style: style });
  }
  function setMeterDb(on: boolean) {
    view.meterDb = on;
    save({ ...settings, meter_db: on });
  }
  function setEqControls(kind: EqControls) {
    view.eqControls = kind;
    save({ ...settings, eq_controls: kind });
  }
  const caps: [number, string][] = [
    [0, "Display rate"],
    [120, "120 fps"],
    [60, "60 fps"],
  ];
  function setFrameCap(cap: number) {
    view.frameCap = cap;
    save({ ...settings, frame_cap: cap });
  }
  function setFrameCapBattery(cap: number) {
    view.frameCapBattery = cap;
    save({ ...settings, frame_cap_battery: cap });
  }
  type Choice = [string, string][];
  const trackStarts: Choice = [
    ["cue", "Its cue point (first memory cue, or where the sound starts)"],
    ["start", "The start of the track (0:00)"],
  ];
  const phraseLengths: Choice = ["4", "8", "16", "32"].map((n) => [n, `${n} bars`]);
  const syncModes: Choice = [
    ["bar", "Bar: tempo, and the downbeats line up"],
    ["beat", "Beat: tempo, and the beats line up"],
    ["tempo", "Tempo only: the deck keeps its own phase"],
  ];
  const syncButtons: Choice = [
    ["toggle", "Click switches sync on and off"],
    ["shift", "Click switches sync on, Shift+click switches it off"],
  ];
  const quantizes: Choice = [
    ["off", "Off"],
    ["1/4", "1/4 beat"],
    ["1/2", "1/2 beat"],
    ["1", "1 beat"],
    ["4", "1 bar (4 beats)"],
  ];
  const timeFormats: Choice = [
    ["static", "Static: the track's own time, whatever the tempo"],
    ["dynamic", "Dynamic: scaled by the tempo fader (real time left)"],
  ];
  /** Save a Playback choice and apply it to the decks at once. */
  function setPlayback(patch: Partial<typeof settings>) {
    const next = { ...settings, ...patch };
    applyPlaybackSettings(next);
    save(next);
  }
  function setZoom(seconds: number) {
    const next = { ...settings, waveform_zoom: seconds };
    for (const d of decks) d.zoom = seconds / 2;
    save(next);
  }
  function chooseMixer(id: string) {
    setMixerModel(id);
    save({ ...settings, mixer_model: id });
  }
</script>

<h3>Decks</h3>
<section>
  {#key refused}
    {#each layouts as [id, title, desc] (id)}
      <label class="option">
        <input type="radio" name="player-decks" checked={deckCount() === deckCount(id)} onchange={() => setDecks(id)} />
        <span><b>{title}</b><span class="desc">{desc}</span></span>
      </label>
    {/each}
  {/key}
  <label class="option">
    <input type="checkbox" checked={ui.performance} onchange={(e) => setPerformance(e.currentTarget.checked)} />
    <span>
      <b>Performance mode</b>
      <span class="desc">In the library, the player sits at the top of the window with the library below it, and the tab bar is hidden. The Performance button in the player switches it off again.</span>
    </span>
  </label>
</section>

<h3>When OpenCrate starts</h3>
<section>
  {#each playerStarts as [start, title, desc] (start)}
    <label class="option">
      <input type="radio" name="player-start" checked={settings.player_start === start} onchange={() => save({ ...settings, player_start: start })} />
      <span><b>{title}</b><span class="desc">{desc}</span></span>
    </label>
  {/each}
  <label class="option">
    <input type="checkbox" checked={settings.player_minimize_elsewhere} onchange={(e) => setMinimizeElsewhere(e.currentTarget.checked)} />
    <span>
      <b>Minimize on other screens</b>
      <span class="desc">Collapses the player while another screen than the library is open, and opens it again back in the library. Music keeps playing.</span>
    </span>
  </label>
</section>
<h3>Playback</h3>
<section>
  <div class="caps pb">
    <label>
      <span>A loaded track starts at</span>
      <select value={settings.track_start} onchange={(e) => setPlayback({ track_start: e.currentTarget.value })}>
        {#each trackStarts as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>Sync matches</span>
      <select value={settings.sync_mode} onchange={(e) => setPlayback({ sync_mode: e.currentTarget.value })}>
        {#each syncModes as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>Sync button</span>
      <select value={settings.sync_button} onchange={(e) => setPlayback({ sync_button: e.currentTarget.value })}>
        {#each syncButtons as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>Quantize new cues and loops to</span>
      <select value={settings.quantize} onchange={(e) => setPlayback({ quantize: e.currentTarget.value })}>
        {#each quantizes as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span title="Used by the phrase tracker above two or four decks">Phrase length</span>
      <select value={settings.phrase_bars} onchange={(e) => setPlayback({ phrase_bars: e.currentTarget.value })}>
        {#each phraseLengths as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>Time display</span>
      <select value={settings.time_format} onchange={(e) => setPlayback({ time_format: e.currentTarget.value })}>
        {#each timeFormats as [v, name] (v)}<option value={v}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>Waveform zoom</span>
      <input type="range" min="2" max="60" step="1" value={settings.waveform_zoom} oninput={(e) => setZoom(+e.currentTarget.value)} />
      <span class="muted">{settings.waveform_zoom} s</span>
    </label>
  </div>
  <p class="desc first">
    Quantize works with each deck's Q button (on by default) and the track's beatgrid. The waveform zoom is how many
    seconds of the track the scrolling waveform shows; the magnifier buttons on a deck still change it for that deck.
  </p>
</section>
<h3>Waveform frame rate</h3>
<section>
  <p class="desc first">
    The waveforms move as smoothly as your screen allows (up to 120 Hz on ProMotion displays). A lower cap uses less
    power.
  </p>
  <div class="caps">
    <label>
      <span>Always</span>
      <select value={settings.frame_cap} onchange={(e) => setFrameCap(+e.currentTarget.value)}>
        {#each caps as [cap, name] (cap)}<option value={cap}>{name}</option>{/each}
      </select>
    </label>
    <label>
      <span>On battery</span>
      <select value={settings.frame_cap_battery} onchange={(e) => setFrameCapBattery(+e.currentTarget.value)}>
        {#each caps as [cap, name] (cap)}<option value={cap}>{cap === 0 ? "Same as always" : name}</option>{/each}
      </select>
    </label>
  </div>
  <label class="option">
    <input type="checkbox" checked={fps.show} onchange={(e) => setShowFps(e.currentTarget.checked)} />
    <span>
      <b>Show the frame rate</b>
      <span class="desc">Shows the screen's refresh rate and the frames drawn per second in the corner of deck A's waveform.</span>
    </span>
  </label>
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
<h3>Level meters</h3>
<section>
  <label class="option">
    <input type="checkbox" checked={settings.meter_db} onchange={(e) => setMeterDb(e.currentTarget.checked)} />
    <span>
      <b>Peak level in dB</b>
      <span class="desc">A number above each deck's level meter: the highest peak just played. 0 dB is full scale; over it the number turns red.</span>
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
    The decks' EQ copies this mixer's bands, crossover points and cut/boost range, so a mix you prepare here sounds close
    to how it will on that mixer. Switching resets the EQ knobs.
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

<style>
  .caps {
    display: flex;
    gap: 20px;
    margin: 8px 0 10px;
  }
  .caps label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .caps.pb {
    flex-direction: column;
    gap: 10px;
  }
  .caps.pb label {
    justify-content: space-between;
    max-width: 640px;
  }
  .caps select {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 4px 6px;
    font: inherit;
  }
</style>
