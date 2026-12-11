<script lang="ts">
  // A deck's big scrolling waveform: drag to scratch, click to jump, zoom
  // in the corner. Redraws only when something visible changed.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, countFrame, decks, livePosition, scratchEnd, scratchMove, scratchStart, seek, view, waveData } from "./playback.svelte";
  import { WaveRenderer, prepareCanvas } from "./render";
  import { deckDrop } from "./drop";

  interface Props {
    deck: number;
    /** Inside one of four decks: no letter or frame, zoom on hover. */
    plain?: boolean;
  }
  let { deck, plain = false }: Props = $props();
  const d = $derived(decks[deck]);

  let canvas: HTMLCanvasElement | undefined = $state();
  let renderer: WaveRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let frame = 0;
  const gate = new FrameGate();

  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    // Every deck's wave feeds the one frame rate meter (in the player's header).
    countFrame(now, paint(now));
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
  const zoomSteps = [1, 2, 4, 8, 16, 30];
  function zoomBy(dir: 1 | -1) {
    // The zoom may be any value from Settings: step from the nearest size.
    const i = zoomSteps.reduce((best, z, k) => (Math.abs(z - d.zoom) < Math.abs(zoomSteps[best] - d.zoom) ? k : best), 0);
    d.zoom = zoomSteps[Math.max(0, Math.min(zoomSteps.length - 1, i + dir))];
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

<div class="wave" class:plain data-deck={deck} use:deckDrop={deck} title="Drop a track here to load it into deck {String.fromCharCode(65 + deck)}">
  {#if !plain}<span class="letter">{String.fromCharCode(65 + deck)}</span>{/if}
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
    border-radius: 3px;
  }
  /* The deck's colour on its waveform's left edge, over the canvas. */
  .wave::after {
    content: "";
    position: absolute;
    inset: 0;
    border-left: 3px solid var(--deck);
    border-radius: 3px;
    pointer-events: none;
  }
  /* In a block: only the playhead takes the deck's colour. */
  .wave.plain::after {
    inset: 0 auto 0 calc(50% - 1px);
    width: 2px;
    border: none;
    border-radius: 0;
    background: var(--deck);
  }
  .plain .zoom {
    opacity: 0;
    top: 2px;
    right: 2px;
  }
  .plain:hover .zoom,
  .plain .zoom:focus-within {
    opacity: 1;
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
    border-radius: 3px;
    cursor: grab;
    touch-action: none;
  }
  canvas.grabbing {
    cursor: grabbing;
  }
  .letter {
    position: absolute;
    left: 9px;
    top: 5px;
    z-index: 1;
    background: var(--deck);
    color: var(--deck-text);
    border-radius: 4px;
    padding: 0 7px;
    font-size: 12px;
    font-weight: 700;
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
    border-radius: 3px;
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
