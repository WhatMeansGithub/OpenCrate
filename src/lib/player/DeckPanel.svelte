<script lang="ts">
  // A deck's controls: track info, the whole-track overview (click to jump)
  // and transport: CUE, play, hot cues, volume.
  import { onDestroy, onMount } from "svelte";
  import { cueDown, cueUp, decks, hotCue, livePosition, load, seek, setVolume, soundingKey, togglePlay, view, waveData } from "./playback.svelte";
  import { OverviewRenderer, prepareCanvas } from "./render";
  import { deckDrop } from "./drop";
  import { formatKey } from "./keys";
  import DeckEq from "./DeckEq.svelte";
  import Cover from "./Cover.svelte";
  import DeckMix from "./DeckMix.svelte";

  interface Props {
    deck: number;
    /** Show "Load selected" (two-deck mode). */
    loadButton?: boolean;
    /** Two decks: sync, master and key sync. */
    mixing?: boolean;
  }
  let { deck, loadButton = false, mixing = false }: Props = $props();
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);
  const letter = (slot: number) => String.fromCharCode(65 + slot);
  // Hot cues A-H as a strip of bars, lit in their colour when set (like
  // the pads on a CDJ or SC6000).
  const hotCues = $derived(Array.from({ length: 8 }, (_, slot) => track?.cues.find((c) => c.slot === slot) ?? null));
  const cueColor = (c: { color: { r: number; g: number; b: number } | null }) =>
    c.color ? `rgb(${c.color.r},${c.color.g},${c.color.b})` : "#3ddc84";
  const bpm = $derived(track?.bpm ? track.bpm * d.tempo : null);
  const key = $derived(soundingKey(deck));

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }

  // Overview and time display update outside Svelte's rendering, and only
  // when they changed.
  let overview: HTMLCanvasElement | undefined = $state();
  let elapsed: HTMLSpanElement | undefined = $state();
  let remaining: HTMLSpanElement | undefined = $state();
  let renderer: OverviewRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let lastTime = "";
  let frame = 0;
  function draw() {
    frame = requestAnimationFrame(draw);
    const pos = livePosition(d);
    const duration = d.loaded?.duration_ms ?? 0;
    const time = `${fmt(pos)}|-${fmt(duration - pos)}`;
    if (time !== lastTime && elapsed && remaining) {
      lastTime = time;
      elapsed.textContent = fmt(pos);
      remaining.textContent = `-${fmt(duration - pos)}`;
    }
    if (!overview) return;
    if (d.version !== rendererVersion) {
      const data = waveData[deck];
      renderer = data ? new OverviewRenderer(data) : null;
      rendererVersion = d.version;
      lastKey = "";
    }
    // The playhead moves about one pixel per second; redraw only then.
    const px = duration ? Math.round((pos / duration) * overview.clientWidth) : 0;
    const key = `${px}|${overview.clientWidth}|${overview.clientHeight}|${view.waveformStyle}|${rendererVersion}|${document.documentElement.dataset.theme}`;
    if (key === lastKey) return;
    lastKey = key;
    const { ctx, w, h, ratio } = prepareCanvas(overview);
    renderer?.draw(ctx, w, h, ratio, pos, view.waveformStyle);
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));

  function clickOverview(e: MouseEvent) {
    if (!d.loaded || !overview) return;
    const rect = overview.getBoundingClientRect();
    seek(deck, ((e.clientX - rect.left) / rect.width) * d.loaded.duration_ms);
  }
</script>

<div class="panel" use:deckDrop={deck}>
  <div class="hotcues" role="group" aria-label="Hot cues">
    {#each hotCues as hc, slot (slot)}
      <button
        class="hc"
        class:set={hc}
        style={hc ? `--hc: ${cueColor(hc)}` : ""}
        disabled={!hc}
        onpointerdown={(e) => e.button === 0 && hc && hotCue(deck, hc.position_ms)}
        onclick={(e) => e.detail === 0 && hc && hotCue(deck, hc.position_ms)}
        title={hc ? `Hot cue ${letter(slot)}${hc.name ? `: ${hc.name}` : ""} (${fmt(hc.position_ms)}) - click to jump and play` : `Hot cue ${letter(slot)}: not set`}
      >
        {letter(slot)}{#if hc?.name}<span class="hcname">{hc.name}</span>{/if}
      </button>
    {/each}
  </div>
  <div class="info">
    <span class="letter">{letter(deck)}</span>
    {#if track && view.showArtwork}<Cover url={d.artUrl} />{/if}
    <div class="title">
      {#if d.loading}
        <span class="muted">Loading…</span>
      {:else if d.error}
        <span class="err" title={d.error}>{d.error}</span>
      {:else if track}
        <b title={track.location}>{track.title}</b>
        <span class="muted">{track.artist}</span>
      {:else}
        <span class="muted">Drag a track here, double-click it, or right-click → Load</span>
      {/if}
    </div>
    {#if track}
      <span class="stat" title={track.bpm ? `Track: ${track.bpm.toFixed(2)} BPM` : "No tempo"}>
        <b class:changed={d.tempo !== 1}>{bpm ? bpm.toFixed(1) : "–"}</b> <span class="muted">BPM</span>
      </span>
      {#if key}<span class="stat" class:changed={d.keyShift !== 0 || (!d.keylock && d.tempo !== 1)} title="Key (as it sounds now)">{formatKey(key)}</span>{/if}
    {/if}
    <span class="time" title="Elapsed / remaining">
      <span bind:this={elapsed}>0:00.0</span>
      <span class="muted" bind:this={remaining}>-0:00.0</span>
    </span>
    {#if loadButton}
      <button
        class="load"
        disabled={view.selectedTrackId === null || d.playing}
        onclick={() => view.selectedTrackId !== null && load(deck, view.selectedTrackId)}
        title={d.playing ? "Stop this deck to load another track" : "Load the track selected in the list into this deck"}
      >
        Load selected
      </button>
    {/if}
  </div>

  <canvas class="overview" bind:this={overview} onclick={clickOverview} aria-label="Track overview: click to jump"></canvas>

  <div class="controls">
    <button
      class="cue"
      onpointerdown={() => cueDown(deck)}
      onpointerup={() => cueUp(deck)}
      onpointerleave={() => cueUp(deck)}
      disabled={!d.loaded}
      title="CUE: while playing, back to the cue point. At the cue point, hold to play."
    >
      CUE
    </button>
    <button
      class="play"
      class:on={d.playing}
      onpointerdown={(e) => e.button === 0 && togglePlay(deck)}
      onclick={(e) => e.detail === 0 && togglePlay(deck)} disabled={!d.loaded} title="Play / pause" aria-label={d.playing ? "Pause" : "Play"}>
      {d.playing ? "❚❚" : "▶"}
    </button>
    <div class="eqslot"><DeckEq {deck} /></div>
    <label class="vol" title="Deck volume">
      <span class="muted">Volume</span>
      <input type="range" min="0" max="1" step="0.01" value={d.volume} oninput={(e) => setVolume(deck, +e.currentTarget.value)} />
      <span class="pct">{Math.round(d.volume * 100)}%</span>
    </label>
  </div>
  <DeckMix {deck} {mixing} />
</div>

<style>
  .panel:global(.drop-hover) {
    outline: 2px dashed var(--accent);
    outline-offset: 3px;
    border-radius: 6px;
  }
  .panel {
    display: grid;
    grid-template-rows: auto auto 24px auto auto;
    gap: 6px;
    min-width: 0;
    font-size: 13px;
  }
  .hotcues {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 3px;
  }
  .hc {
    height: 14px;
    padding: 0 5px;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
    font: inherit;
    font-size: 9px;
    font-weight: 700;
    line-height: 12px;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .hc:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .hc.set {
    background: var(--hc);
    border-color: var(--hc);
    color: #000;
    cursor: pointer;
    box-shadow: 0 0 6px color-mix(in srgb, var(--hc) 55%, transparent);
  }
  .hc.set:hover {
    filter: brightness(1.15);
  }
  .hc.set:active {
    filter: brightness(0.9);
  }
  .hcname {
    font-weight: 500;
    margin-left: 5px;
  }
  .info {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    height: 22px;
  }
  .letter {
    flex: none;
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 4px;
    padding: 0 6px;
    font-weight: 700;
    font-size: 11px;
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .title b {
    margin-right: 6px;
  }
  .stat,
  .time {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .time {
    display: flex;
    gap: 6px;
    min-width: 118px;
    justify-content: flex-end;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
  }
  .overview {
    display: block;
    width: 100%;
    height: 100%;
    background: var(--bg);
    border-radius: 5px;
    cursor: pointer;
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    min-width: 0;
  }
  button {
    font: inherit;
    border-radius: 6px;
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .cue,
  .play {
    width: 50px;
    height: 32px;
    font-weight: 700;
    flex: none;
  }
  .cue {
    color: #ffb454;
    border-color: #ffb454;
  }
  .play {
    color: var(--ok);
    border-color: var(--ok);
    font-size: 14px;
  }
  .play.on {
    background: var(--ok-bg);
  }
  .changed {
    color: var(--accent);
  }
  .eqslot {
    margin-left: auto;
  }
  .vol {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
    font-size: 12px;
  }
  .vol input {
    width: 90px;
  }
  .pct {
    width: 34px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .load {
    flex: none;
    font-size: 12px;
    padding: 2px 10px;
    background: none;
  }
</style>
