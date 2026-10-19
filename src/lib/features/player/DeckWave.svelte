<script lang="ts">
  // A deck's big scrolling waveform: drag to scratch, click to jump, zoom
  // in the corner. Redraws only when something visible changed.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, countFrame, decks, fps, livePosition, scratchEnd, scratchMove, scratchStart, seek, view, waveData } from "./playback.svelte";
  import { WaveRenderer, prepareCanvas } from "./render";
  import { deckDrop } from "./drop";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);

  let canvas: HTMLCanvasElement | undefined = $state();
  let renderer: WaveRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let frame = 0;
  const gate = new FrameGate();

  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    // Deck A's wave measures the frame rate (deck B's is drawn alike).
    const drew = paint(now);
    if (deck === 0) countFrame(now, drew);
  }

  /** Draw if a frame is due and something visible changed. */
  function paint(now: number): boolean {
    if (!canvas || !gate.due(now)) return false;
    const data = waveData[deck];
    if (d.version !== rendererVersion) {
      renderer = data ? new WaveRenderer(data) : null;
      rendererVersion = d.version;
      lastKey = "";
    }
    const pos = livePosition(d);
    const key = `${pos.toFixed(1)}|${canvas.clientWidth}|${canvas.clientHeight}|${d.zoom}|${view.waveformStyle}|${d.cueMs}|${d.tempo.toFixed(4)}|${d.editRev}|${rendererVersion}|${document.documentElement.dataset.theme}|${d.loop?.start}|${d.loop?.end}|${d.looping}|${d.loopInMs}`;
    if (key === lastKey) return false; // nothing changed: no work this frame
    lastKey = key;
    const { ctx, w, h, ratio } = prepareCanvas(canvas);
    if (renderer) renderer.draw(ctx, w, h, ratio, pos, d.zoom, view.waveformStyle, d.cueMs, d.tempo, { loop: d.loop, on: d.looping, inMs: d.loopInMs });
    else {
      ctx.fillStyle = "rgba(128,128,128,0.5)";
      ctx.fillRect(Math.round(w / 2) - 1, 0, 2, h);
    }
    return true;
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));

  // Scratching: hold and drag; dragging left pushes the track forward,
  // like moving a record. A click without dragging jumps there.
  let drag: { x: number; startMs: number; moved: boolean; msPerPx: number } | null = null;
  function down(e: PointerEvent) {
    if (!d.loaded || !canvas) return;
    canvas.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, startMs: livePosition(d), moved: false, msPerPx: (d.zoom * 2000 * d.tempo) / canvas.clientWidth };
    scratchStart(deck);
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    if (Math.abs(dx) > 2) drag.moved = true;
    if (drag.moved) scratchMove(deck, drag.startMs - dx * drag.msPerPx);
  }
  async function up(e: PointerEvent) {
    if (!drag || !canvas) return;
    const { moved, startMs, msPerPx } = drag;
    drag = null;
    await scratchEnd(deck);
    if (!moved) {
      const rect = canvas.getBoundingClientRect();
      seek(deck, startMs + (e.clientX - rect.left - rect.width / 2) * msPerPx);
    }
  }
  const zoomSteps = [1, 2, 4, 8, 16];
  function zoomBy(dir: 1 | -1) {
    const i = zoomSteps.indexOf(d.zoom);
    d.zoom = zoomSteps[Math.max(0, Math.min(zoomSteps.length - 1, (i < 0 ? 2 : i) + dir))];
  }
</script>

{#snippet magnifier(plus: boolean)}
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
    <circle cx="6.5" cy="6.5" r="4.75" fill="none" stroke="currentColor" stroke-width="1.5" />
    <line x1="10" y1="10" x2="14.5" y2="14.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
    <line x1="4.25" y1="6.5" x2="8.75" y2="6.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
    {#if plus}<line x1="6.5" y1="4.25" x2="6.5" y2="8.75" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />{/if}
  </svg>
{/snippet}

<div class="wave" use:deckDrop={deck} title="Drop a track here to load it into deck {String.fromCharCode(65 + deck)}">
  <span class="letter">{String.fromCharCode(65 + deck)}</span>
  {#if fps.show && deck === 0}
    <span class="fps" title="Display refreshes per second / waveform frames drawn per second">
      {fps.display} Hz · {fps.drawn} fps
    </span>
  {/if}
  <canvas
    bind:this={canvas}
    class:grabbing={d.scratching}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    aria-label="Deck {String.fromCharCode(65 + deck)} waveform: drag to scratch, click to jump"
  ></canvas>
  <div class="zoom" role="group" aria-label="Zoom">
    <button onclick={() => zoomBy(1)} title="Zoom out (show more of the track)" aria-label="Zoom out">
      {@render magnifier(false)}
    </button>
    <span title="Seconds shown on screen">{d.zoom * 2} s</span>
    <button onclick={() => zoomBy(-1)} title="Zoom in (show less of the track)" aria-label="Zoom in">
      {@render magnifier(true)}
    </button>
  </div>
</div>

<style>
  .wave {
    position: relative;
    height: 100%;
    min-height: 0;
    border-radius: 6px;
  }
  .wave:global(.drop-hover) {
    outline: 2px dashed var(--accent);
    outline-offset: 1px;
  }
  /* Pinned to the box: the canvas's own pixel size must never feed back
     into the layout (newer WebKit grows it a little every frame). */
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    background: var(--bg);
    border-radius: 6px;
    cursor: grab;
    touch-action: none;
  }
  canvas.grabbing {
    cursor: grabbing;
  }
  .letter {
    position: absolute;
    left: 6px;
    top: 5px;
    z-index: 1;
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 4px;
    padding: 0 5px;
    font-size: 11px;
    font-weight: 700;
    pointer-events: none;
  }
  .fps {
    position: absolute;
    left: 6px;
    bottom: 4px;
    z-index: 1;
    padding: 0 5px;
    border-radius: 3px;
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    color: var(--muted);
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    pointer-events: none;
  }
  .zoom {
    position: absolute;
    right: 6px;
    top: 5px;
    display: flex;
    align-items: center;
    gap: 2px;
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 1px;
    font-size: 11px;
  }
  .zoom span {
    min-width: 34px;
    text-align: center;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .zoom button {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 20px;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    font-size: 14px;
    line-height: 1;
    border-radius: 4px;
    cursor: pointer;
  }
  .zoom button:hover {
    background: var(--hover);
  }
</style>
