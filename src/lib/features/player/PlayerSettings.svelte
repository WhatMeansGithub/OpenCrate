<script lang="ts">
  // Settings → Player & mixer.
  import type { EqControls, PlayerStart, WaveformStyle } from "$lib/api";
  import type { SettingsPageProps } from "$lib/features/types";
  import { fps, setMixerModel, setShowFps, view } from "./playback.svelte";

  let { settings, save }: SettingsPageProps = $props();

  const playerStarts: [PlayerStart, string, string][] = [
    ["maximized", "Start maximized", "The player is open when Krate starts."],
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

  function setMinimizeElsewhere(on: boolean) {
    view.minimizeElsewhere = on;
    save({ ...settings, player_minimize_elsewhere: on });
  }
  function setWaveformStyle(style: WaveformStyle) {
    view.waveformStyle = style;
    save({ ...settings, waveform_style: style });
  }
  function setEqControls(kind: EqControls) {
    view.eqControls = kind;
    save({ ...settings, eq_controls: kind });
  }
  const caps: [number, string][] = [
    [0, "Display rate"],
    [120, "120 fps"],
    [60, "60 fps"],
    [30, "30 fps"],
  ];
  function setFrameCap(cap: number) {
    view.frameCap = cap;
    save({ ...settings, frame_cap: cap });
  }
  function setFrameCapBattery(cap: number) {
    view.frameCapBattery = cap;
    save({ ...settings, frame_cap_battery: cap });
  }
  function chooseMixer(id: string) {
    setMixerModel(id);
    save({ ...settings, mixer_model: id });
  }
</script>

<h3>When Krate starts</h3>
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
  .caps select {
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 4px 6px;
    font: inherit;
  }
</style>
