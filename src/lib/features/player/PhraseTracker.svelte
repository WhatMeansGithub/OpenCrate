<script lang="ts">
  // The phrase tracker above two or four decks: one lane per deck on a
  // shared time axis (real seconds, the middle is now), so beatmatched
  // decks' beats line up vertically. Phrase starts are tall marks in the
  // deck's colour, every other phrase is lightly shaded. Right of each
  // lane: the bar of the phrase, and how it sits against the tempo master's.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, decks, gridOf, letter, livePosition, view } from "./playback.svelte";
  import { nearestBeat, type Beat } from "./grid";
  import { offsetLabel, phraseBar, phraseBeat, phraseGrid, phraseOffset, type PhraseGrid } from "./phrase";
  import { prepareCanvas, themeColors } from "./render";

  interface Props {
    /** Decks shown, in lane order. */
    count: number;
  }
  let { count }: Props = $props();

  /** Seconds on each side of "now". */
  const HALF_SECONDS = 20;
  const LANE = 11;

  let canvas: HTMLCanvasElement | undefined = $state();
  /** The readouts; set only when their text changes. */
  let readouts = $state<{ bar: string; offset: string; on: boolean }[]>(
    Array.from({ length: 4 }, () => ({ bar: "", offset: "", on: false })),
  );
  let lastKey = "";
  let frame = 0;
  const gate = new FrameGate();

  // A grid's phrases, worked out once (the beats array is new after an edit).
  const grids = new WeakMap<Beat[], { bars: number; grid: PhraseGrid | null }>();
  function gridFor(beats: Beat[]): PhraseGrid | null {
    let known = grids.get(beats);
    if (known?.bars !== view.phraseBars) {
      known = { bars: view.phraseBars, grid: phraseGrid(beats, view.phraseBars) };
      grids.set(beats, known);
    }
    return known.grid;
  }

  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!canvas || !gate.due(now)) return;
    const width = canvas.clientWidth;
    const pxPerSecond = width / (HALF_SECONDS * 2);
    const master = view.master !== null && view.master < count ? view.master : null;
    const lanes = decks.slice(0, count).map((d, i) => {
      const beats = gridOf(i);
      const grid = d.loaded ? gridFor(beats) : null;
      const pos = livePosition(d, now);
      const speed = (d.playing ? d.speed : d.tempo) || 1;
      return { d, beats, grid, pos, speed, beat: grid ? phraseBeat(beats, grid, pos) : 0 };
    });

    lanes.forEach((lane, i) => {
      let bar = "";
      let offset = "";
      if (lane.grid) {
        bar = `bar ${phraseBar(lane.grid, lane.beat)}/${view.phraseBars}`;
        const m = master === null || master === i ? null : lanes[master];
        if (m?.grid) offset = offsetLabel(lane.grid, phraseOffset(lane.grid, lane.beat, m.beat));
        else if (master === i) offset = "master";
      } else if (lane.d.loaded) bar = "no beatgrid";
      const r = readouts[i];
      if (r.bar !== bar) r.bar = bar;
      if (r.offset !== offset) r.offset = offset;
      if (r.on !== (offset === "✓")) r.on = offset === "✓";
    });

    // Redraw only when something moved by a pixel or changed.
    const key = `${width}|${count}|${view.phraseBars}|${document.documentElement.dataset.theme}|${lanes
      .map((l) => `${l.d.version}.${l.d.editRev}.${l.grid ? Math.round((l.pos / 1000 / l.speed) * pxPerSecond) : "-"}.${l.speed.toFixed(3)}`)
      .join(",")}`;
    if (key === lastKey) return;
    lastKey = key;

    const { ctx, w, h, ratio } = prepareCanvas(canvas);
    ctx.clearRect(0, 0, w, h);
    const colors = themeColors();
    const css = getComputedStyle(document.documentElement);
    const lane = h / count;
    const middle = Math.round(w / 2);
    const scale = w / (HALF_SECONDS * 2);
    const thin = Math.max(1, Math.round(ratio));
    lanes.forEach((l, i) => {
      const top = Math.round(i * lane) + thin;
      const height = Math.round(lane) - thin * 2;
      ctx.globalAlpha = 0.18;
      ctx.fillStyle = colors.muted;
      ctx.fillRect(0, top + Math.floor(height / 2), w, thin);
      if (!l.grid) return;
      const deck = css.getPropertyValue(`--deck-${"abcd"[i]}`).trim() || colors.text;
      const x = (ms: number) => middle + ((ms - l.pos) / 1000 / l.speed) * scale;
      const reach = HALF_SECONDS * 1000 * l.speed;
      let k = Math.max(0, nearestBeat(l.beats, l.pos - reach) - 1);
      for (; k < l.beats.length && l.beats[k].t <= l.pos + reach; k++) {
        const n = k - l.grid.origin;
        const at = Math.round(x(l.beats[k].t));
        const inPhrase = ((n % l.grid.length) + l.grid.length) % l.grid.length;
        // Shade every other phrase, beat by beat.
        if (Math.floor(n / l.grid.length) % 2 !== 0 && k + 1 < l.beats.length) {
          ctx.globalAlpha = 0.16;
          ctx.fillStyle = deck;
          ctx.fillRect(at, top, Math.round(x(l.beats[k + 1].t)) - at, height);
        }
        if (inPhrase === 0) {
          ctx.globalAlpha = 1;
          ctx.fillStyle = deck;
          ctx.fillRect(at - thin, top, thin * 2, height);
        } else {
          const bar = l.beats[k].n === 1;
          const tall = Math.round(height * (bar ? 0.65 : 0.3));
          ctx.globalAlpha = bar ? 0.55 : 0.3;
          ctx.fillStyle = bar ? colors.text : colors.muted;
          ctx.fillRect(at, top + Math.round((height - tall) / 2), thin, tall);
        }
      }
    });
    // Now.
    ctx.globalAlpha = 0.9;
    ctx.fillStyle = colors.text;
    ctx.fillRect(middle, 0, thin, h);
    ctx.globalAlpha = 1;
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));
</script>

<div class="tracker" role="group" aria-label="Phrase tracker" style:--lane="{LANE}px" style:--count={count}>
  <div class="letters">
    {#each { length: count } as _, i (i)}
      <span data-deck={i}>{letter(i)}</span>
    {/each}
  </div>
  <div class="lanes">
    <canvas bind:this={canvas} aria-label="Beats and phrases of the decks, the middle is now"></canvas>
  </div>
  <div class="readouts">
    {#each { length: count } as _, i (i)}
      <div title="Deck {letter(i)}: the bar of its {view.phraseBars}-bar phrase, and how its phrase sits against the tempo master's">
        <span class="bar">{readouts[i].bar}</span>
        <span class="offset" class:ok={readouts[i].on}>{readouts[i].offset}</span>
      </div>
    {/each}
  </div>
</div>

<style>
  .tracker {
    display: grid;
    grid-template-columns: 12px minmax(0, 1fr) 176px;
    column-gap: 8px;
    height: calc(var(--lane) * var(--count));
    flex: none;
    font-size: 9px;
    line-height: var(--lane);
  }
  .letters,
  .readouts {
    display: grid;
    grid-auto-rows: var(--lane);
  }
  .letters span {
    color: var(--deck);
    font-weight: 700;
    text-align: center;
  }
  .lanes {
    position: relative;
    min-width: 0;
    background: var(--bg);
    border-radius: 3px;
  }
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
  }
  .readouts div {
    display: grid;
    grid-template-columns: 58px 1fr;
    gap: 6px;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .bar {
    color: var(--muted);
  }
  .offset {
    color: var(--text);
  }
  .offset.ok {
    color: var(--ok);
    font-weight: 700;
  }
</style>
