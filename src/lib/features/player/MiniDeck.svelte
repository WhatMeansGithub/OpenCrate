<script lang="ts">
  // One deck in the minimized player: play/pause, title, time and a thin
  // overview (click to jump). Only shown while a track is loaded.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, decks, livePosition, seek, togglePlay, view, waveData } from "./playback.svelte";
  import { ui } from "$lib/ui.svelte";
  import { OverviewRenderer, prepareCanvas } from "./render";
  import { deckDrop } from "./drop";
  import Cover from "./Cover.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${Math.floor(s % 60)
      .toString()
      .padStart(2, "0")}`;
  }

  let overview: HTMLCanvasElement | undefined = $state();
  let time: HTMLSpanElement | undefined = $state();
  let renderer: OverviewRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let lastTime = "";
  let frame = 0;
  const gate = new FrameGate();
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!gate.due(now)) return;
    const pos = livePosition(d);
    const duration = d.loaded?.duration_ms ?? 0;
    const t = `${fmt(pos)} / -${fmt(duration - pos)}`;
    if (t !== lastTime && time) {
      lastTime = t;
      time.textContent = t;
    }
    if (!overview) return;
    if (d.version !== rendererVersion) {
      const data = waveData[deck];
      renderer = data ? new OverviewRenderer(data) : null;
      rendererVersion = d.version;
      lastKey = "";
    }
    const px = duration ? Math.round((pos / duration) * overview.clientWidth) : 0;
    const key = `${px}|${overview.clientWidth}|${overview.clientHeight}|${view.waveformStyle}|${rendererVersion}|${d.editRev}|${document.documentElement.dataset.theme}`;
    if (key === lastKey) return;
    lastKey = key;
    const { ctx, w, h, ratio } = prepareCanvas(overview);
    renderer?.draw(ctx, w, h, ratio, pos, view.waveformStyle, d.editRev);
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));

  function jump(e: MouseEvent) {
    if (!d.loaded || !overview) return;
    const rect = overview.getBoundingClientRect();
    seek(deck, ((e.clientX - rect.left) / rect.width) * d.loaded.duration_ms);
  }
</script>

{#if d.loaded}
  <div class="mini" use:deckDrop={deck}>
    <button
      class="play"
      class:on={d.playing}
      onpointerdown={(e) => e.button === 0 && togglePlay(deck)}
      onclick={(e) => e.detail === 0 && togglePlay(deck)} aria-label={d.playing ? "Pause" : "Play"} title="Deck {String.fromCharCode(65 + deck)}: play / pause">
      {d.playing ? "❚❚" : "▶"}
    </button>
    <span class="letter" data-deck={deck}>{String.fromCharCode(65 + deck)}</span>
    {#if ui.showArtwork}<Cover url={d.artUrl} />{/if}
    <span class="title" title="{d.loaded.track.title} – {d.loaded.track.artist}">
      <b>{d.loaded.track.title}</b> <span class="muted">{d.loaded.track.artist}</span>
    </span>
    <div class="overview-box">
      <canvas class="overview" bind:this={overview} onclick={jump} aria-label="Track overview: click to jump"></canvas>
    </div>
    <span class="time" bind:this={time}></span>
  </div>
{/if}

<style>
  .mini {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
    font-size: 12px;
    border-radius: 3px;
  }
  .mini:global(.drop-hover) {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  .play {
    width: 34px;
    height: 22px;
    flex: none;
    font: inherit;
    font-size: 11px;
    font-weight: 700;
    border-radius: var(--pb-radius);
    border: 1px solid var(--ok);
    color: var(--ok);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    cursor: pointer;
  }
  .play:active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  .play.on {
    background: var(--ok-bg);
  }
  .letter {
    flex: none;
    background: var(--deck);
    color: var(--deck-text);
    border-radius: 4px;
    padding: 0 5px;
    font-size: 10px;
    font-weight: 700;
  }
  .title {
    flex: 0 1 auto;
    max-width: 40%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .muted {
    color: var(--muted);
  }
  /* The canvas is pinned to its box (see DeckWave). */
  .overview-box {
    position: relative;
    flex: 1;
    min-width: 60px;
    height: 18px;
  }
  .overview {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    background: var(--bg);
    border-radius: 4px;
    cursor: pointer;
  }
  .time {
    flex: none;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
    min-width: 84px;
    text-align: right;
  }
</style>
