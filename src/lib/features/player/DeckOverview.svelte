<script lang="ts">
  // A deck's whole-track overview: click to jump. Draws outside Svelte's
  // rendering, and only when something visible changed.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, decks, livePosition, seek, view, waveData } from "./playback.svelte";
  import { OverviewRenderer, prepareCanvas } from "./render";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);

  let canvas: HTMLCanvasElement | undefined = $state();
  let renderer: OverviewRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let frame = 0;
  const gate = new FrameGate();
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    // No size while a deck's tools take its place: nothing to draw on.
    if (!canvas || !canvas.clientWidth || !canvas.clientHeight || !gate.due(now)) return;
    const pos = livePosition(d);
    const duration = d.loaded?.duration_ms ?? 0;
    if (d.version !== rendererVersion) {
      const data = waveData[deck];
      renderer = data ? new OverviewRenderer(data) : null;
      rendererVersion = d.version;
      lastKey = "";
    }
    // The playhead moves about one pixel per second; redraw only then.
    const px = duration ? Math.round((pos / duration) * canvas.clientWidth) : 0;
    const key = `${px}|${canvas.clientWidth}|${canvas.clientHeight}|${view.waveformStyle}|${rendererVersion}|${d.editRev}|${document.documentElement.dataset.theme}|${d.loop?.start}|${d.loop?.end}|${d.looping}`;
    if (key === lastKey) return;
    lastKey = key;
    const { ctx, w, h, ratio } = prepareCanvas(canvas);
    renderer?.draw(ctx, w, h, ratio, pos, view.waveformStyle, d.editRev, { loop: d.loop, on: d.looping, inMs: null });
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));

  function click(e: MouseEvent) {
    if (!d.loaded || !canvas) return;
    const rect = canvas.getBoundingClientRect();
    seek(deck, ((e.clientX - rect.left) / rect.width) * d.loaded.duration_ms);
  }
</script>

<!-- The canvas is pinned to its box (see DeckWave); the parent sizes it. -->
<div class="overview-box">
  <canvas bind:this={canvas} onclick={click} aria-label="Track overview: click to jump"></canvas>
</div>

<style>
  .overview-box {
    position: relative;
    height: 24px;
    min-width: 0;
  }
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    background: var(--bg);
    border-radius: 3px;
    cursor: pointer;
  }
</style>
