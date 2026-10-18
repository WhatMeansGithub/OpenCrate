<script lang="ts">
  // One deck: track info, a scrolling waveform with beatgrid and cues, a
  // full-track overview to click-seek, and transport controls.
  import { onDestroy, onMount } from "svelte";
  import { getSettings, type Cue, type Rgb, type WaveformStyle } from "$lib/api";
  import {
    DETAIL_PER_SECOND,
    cueDown,
    cueUp,
    decks,
    hotCue,
    livePosition,
    load,
    scratchEnd,
    scratchMove,
    scratchStart,
    seek,
    setVolume,
    togglePlay,
    view,
  } from "./playback.svelte";

  interface Props {
    deck: number;
    /** "full": big waveform and pads; "simple": one compact row. */
    variant?: "full" | "simple";
    /** Show a button to load the track selected in the list. */
    loadButton?: boolean;
    /** Shorter waveform, for two decks. */
    half?: boolean;
  }
  let { deck, variant = "full", loadButton = false, half = false }: Props = $props();
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);

  let wave: HTMLCanvasElement | undefined = $state();
  let overview: HTMLCanvasElement | undefined = $state();
  /** Seconds visible on each side of the playhead. */
  let zoom = $state(4);
  let now = $state(0);
  let frame = 0;

  const hotCues = $derived(
    Array.from({ length: 8 }, (_, slot) => track?.cues.find((c) => c.slot === slot) ?? null),
  );
  const css = (c: Rgb | null, fallback: string) => (c ? `rgb(${c.r},${c.g},${c.b})` : fallback);

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }

  /** Canvas sized to its element at the screen's pixel density. */
  function prepare(canvas: HTMLCanvasElement) {
    const ratio = window.devicePixelRatio || 1;
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    if (canvas.width !== Math.round(w * ratio) || canvas.height !== Math.round(h * ratio)) {
      canvas.width = Math.round(w * ratio);
      canvas.height = Math.round(h * ratio);
    }
    const ctx = canvas.getContext("2d")!;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return { ctx, w, h };
  }

  /** Every beat time (ms) between `from` and `to`, with whether it starts a bar. */
  function beats(from: number, to: number): [number, boolean][] {
    const grid = track?.beatgrid ?? [];
    const out: [number, boolean][] = [];
    grid.forEach((m, k) => {
      const end = k + 1 < grid.length ? grid[k + 1].position_ms : Infinity;
      const step = 60000 / m.bpm;
      const first = Math.max(0, Math.ceil((from - m.position_ms) / step));
      for (let n = first; ; n++) {
        const t = m.position_ms + n * step;
        if (t >= end || t > to) break;
        const beatNo = (m.beat_number - 1 + n) % m.beats_per_bar;
        out.push([t, beatNo === 0]);
      }
    });
    return out;
  }

  function draw() {
    now = performance.now();
    const colors = getComputedStyle(document.documentElement);
    const accent = colors.getPropertyValue("--accent").trim() || "#4f8cff";
    const text = colors.getPropertyValue("--text").trim() || "#fff";
    const muted = colors.getPropertyValue("--muted").trim() || "#888";
    const loaded = d.loaded;
    const pos = livePosition(d, now);

    if (wave) {
      const { ctx, w, h } = prepare(wave);
      if (loaded) {
        const msPerPx = (zoom * 2000) / w;
        const mid = h / 2;
        // Waveform: peak of the detail values under each pixel column.
        for (let x = 0; x < w; x++) {
          const t0 = pos + (x - w / 2) * msPerPx;
          const i0 = Math.floor((t0 / 1000) * DETAIL_PER_SECOND);
          const i1 = Math.max(i0 + 1, Math.floor(((t0 + msPerPx) / 1000) * DETAIL_PER_SECOND));
          column(ctx, loaded, i0, i1, x, mid, mid - 4, x < w / 2 ? 0.5 : 1);
        }
        ctx.globalAlpha = 1;
        // Loops.
        for (const l of loaded.track.loops) {
          const x0 = w / 2 + (l.start_ms - pos) / msPerPx;
          const x1 = w / 2 + (l.end_ms - pos) / msPerPx;
          if (x1 < 0 || x0 > w) continue;
          ctx.fillStyle = css(l.color, "#ffb454");
          ctx.globalAlpha = 0.15;
          ctx.fillRect(x0, 0, x1 - x0, h);
          ctx.globalAlpha = 1;
        }
        // Beatgrid: bar lines stronger than beats.
        for (const [t, bar] of beats(pos - zoom * 1000, pos + zoom * 1000)) {
          const x = Math.round(w / 2 + (t - pos) / msPerPx) + 0.5;
          ctx.strokeStyle = bar ? text : muted;
          ctx.globalAlpha = bar ? 0.55 : 0.25;
          ctx.beginPath();
          ctx.moveTo(x, 0);
          ctx.lineTo(x, bar ? h : 10);
          if (!bar) {
            ctx.moveTo(x, h - 10);
            ctx.lineTo(x, h);
          }
          ctx.stroke();
        }
        ctx.globalAlpha = 1;
        // Cues: hot cues on top with their letter, memory cues at the bottom.
        for (const c of loaded.track.cues) {
          const x = w / 2 + (c.position_ms - pos) / msPerPx;
          if (x < -10 || x > w + 10) continue;
          drawCue(ctx, c, x, h);
        }
        const cueX = w / 2 + (d.cueMs - pos) / msPerPx;
        ctx.fillStyle = "#ffb454";
        ctx.beginPath();
        ctx.moveTo(cueX - 5, h);
        ctx.lineTo(cueX + 5, h);
        ctx.lineTo(cueX, h - 7);
        ctx.fill();
      }
      // Playhead.
      ctx.fillStyle = text;
      ctx.fillRect(Math.round(w / 2) - 1, 0, 2, h);
    }

    if (overview) {
      const { ctx, w, h } = prepare(overview);
      if (loaded) {
        const detail = loaded.detail;
        const per = detail.length / w;
        const played = (pos / loaded.duration_ms) * w;
        for (let x = 0; x < w; x++) {
          column(ctx, loaded, Math.floor(x * per), Math.max(Math.floor(x * per) + 1, Math.floor((x + 1) * per)), x, h / 2, h / 2 - 1, x < played ? 0.45 : 0.9);
        }
        ctx.globalAlpha = 1;
        for (const c of loaded.track.cues) {
          const x = (c.position_ms / loaded.duration_ms) * w;
          ctx.fillStyle = c.slot === null ? "#ff5050" : css(c.color, accent);
          ctx.fillRect(x - 1, c.slot === null ? h - 4 : 0, 2, 4);
        }
        ctx.fillStyle = text;
        ctx.fillRect(Math.round(played) - 1, 0, 2, h);
      }
    }
    frame = requestAnimationFrame(draw);
  }

  // Waveform colours per style.
  const BLUE = "#2f8fff";
  const TRI = ["#1f5fe0", "#ff9a1f", "#f2f2f2"]; // bass, mids, highs
  // Mids and highs carry less energy than bass; weigh them up for colour.
  const RGB_WEIGHT = [1, 1.2, 1.8];

  /** Draw one waveform column from detail/band values [i0, i1), mirrored
   * around `mid` with up to `half` pixels each way. */
  function column(
    ctx: CanvasRenderingContext2D,
    loaded: NonNullable<typeof d.loaded>,
    i0: number,
    i1: number,
    x: number,
    mid: number,
    half: number,
    alpha: number,
  ) {
    const from = Math.max(0, i0);
    const to = Math.min(loaded.detail.length, i1);
    if (from >= to) return;
    let v = 0;
    const band = [0, 0, 0];
    for (let i = from; i < to; i++) {
      v = Math.max(v, loaded.detail[i]);
      for (let b = 0; b < 3; b++) band[b] = Math.max(band[b], loaded.bands[b][i] ?? 0);
    }
    if (v === 0) return;
    ctx.globalAlpha = alpha;
    const style: WaveformStyle = view.waveformStyle;
    const outer = (v / 255) * half;
    if (style === "triband") {
      // Same outline as the other styles; the bands share it in proportion
      // to their level, largest drawn first so every band stays visible.
      const top = Math.max(band[0], band[1], band[2], 1);
      const layers = [0, 1, 2].sort((a, b) => band[b] - band[a]);
      for (const b of layers) {
        const hgt = (band[b] / top) * outer;
        if (hgt <= 0) continue;
        ctx.fillStyle = TRI[b];
        ctx.fillRect(x, mid - hgt, 1, hgt * 2);
      }
    } else {
      if (style === "rgb") {
        // Red = bass, green = mids, blue = highs, brightened to full.
        const w = band.map((b, i) => b * RGB_WEIGHT[i]);
        const m = Math.max(w[0], w[1], w[2], 1);
        ctx.fillStyle = `rgb(${(w[0] / m) * 255},${(w[1] / m) * 255},${(w[2] / m) * 255})`;
      } else {
        ctx.fillStyle = BLUE;
      }
      ctx.fillRect(x, mid - outer, 1, outer * 2);
    }
    ctx.globalAlpha = 1;
  }

  function drawCue(ctx: CanvasRenderingContext2D, c: Cue, x: number, h: number) {
    if (c.slot === null) {
      ctx.fillStyle = "#ff5050";
      ctx.beginPath();
      ctx.moveTo(x - 5, h);
      ctx.lineTo(x + 5, h);
      ctx.lineTo(x, h - 8);
      ctx.fill();
      return;
    }
    const color = css(c.color, "#3ddc84");
    ctx.fillStyle = color;
    ctx.fillRect(x - 0.5, 0, 1, h);
    ctx.fillRect(x, 0, 14, 13);
    ctx.fillStyle = "#000";
    ctx.font = "bold 10px system-ui, sans-serif";
    ctx.fillText(String.fromCharCode(65 + c.slot), x + 3, 10);
  }

  onMount(() => {
    frame = requestAnimationFrame(draw);
    getSettings()
      .then((s) => (view.waveformStyle = s.waveform_style))
      .catch(() => {});
  });
  onDestroy(() => cancelAnimationFrame(frame));

  function clickOverview(e: MouseEvent) {
    if (!d.loaded || !overview) return;
    const rect = overview.getBoundingClientRect();
    seek(deck, ((e.clientX - rect.left) / rect.width) * d.loaded.duration_ms);
  }
  // Scratching: hold the waveform and drag. Dragging left pushes the
  // track forward, like moving a record. A click without dragging jumps
  // to that spot instead.
  let drag: { x: number; startMs: number; moved: boolean; msPerPx: number } | null = null;
  function waveDown(e: PointerEvent) {
    if (!d.loaded || !wave) return;
    wave.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, startMs: livePosition(d), moved: false, msPerPx: (zoom * 2000) / wave.clientWidth };
    scratchStart(deck);
  }
  function waveMove(e: PointerEvent) {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    if (Math.abs(dx) > 2) drag.moved = true;
    if (drag.moved) scratchMove(deck, drag.startMs - dx * drag.msPerPx);
  }
  async function waveUp(e: PointerEvent) {
    if (!drag || !wave) return;
    const { moved, startMs, msPerPx } = drag;
    drag = null;
    await scratchEnd(deck);
    if (!moved) {
      const rect = wave.getBoundingClientRect();
      seek(deck, startMs + (e.clientX - rect.left - rect.width / 2) * msPerPx);
    }
  }

  const position = $derived(livePosition(d, now));
</script>

<div class="deck" class:empty={!d.loaded} class:simple={variant === "simple"} class:half>
  <div class="info">
    <span class="letter">{String.fromCharCode(65 + deck)}</span>
    {#if d.loading}
      <span class="muted">Loading…</span>
    {:else if d.error}
      <span class="err" title={d.error}>{d.error}</span>
    {:else if track}
      <span class="title" title={track.location}><b>{track.title}</b> <span class="muted">{track.artist}</span></span>
      <span class="stat">{track.bpm ? track.bpm.toFixed(2) : "–"} <span class="muted">BPM</span></span>
      {#if track.musical_key}<span class="stat">{track.musical_key}</span>{/if}
      <span class="stat time">{fmt(position)} <span class="muted">/ -{fmt((d.loaded?.duration_ms ?? 0) - position)}</span></span>
    {:else}
      <span class="muted">Double-click a track to load it.</span>
    {/if}
    {#if loadButton}
      <button
        class="load"
        disabled={view.selectedTrackId === null || d.playing}
        onclick={() => view.selectedTrackId !== null && load(deck, view.selectedTrackId)}
        title={d.playing ? "Stop this deck to load another track" : "Load the track selected in the list"}
      >
        Load selected
      </button>
    {/if}
  </div>

  {#if variant === "full"}
    <canvas
      class="wave"
      class:grabbing={d.scratching}
      bind:this={wave}
      onpointerdown={waveDown}
      onpointermove={waveMove}
      onpointerup={waveUp}
      onpointercancel={waveUp}
      aria-label="Waveform: drag to scratch, click to jump"
    ></canvas>
  {/if}
  <canvas class="overview" bind:this={overview} onclick={clickOverview} aria-label="Track overview"></canvas>

  <div class="controls">
    <button
      class="cue"
      onpointerdown={() => cueDown(deck)}
      onpointerup={() => cueUp(deck)}
      onpointerleave={() => cueUp(deck)}
      disabled={!d.loaded}
      title="Cue: hold at the cue point to play; while playing, back to the cue point"
    >
      CUE
    </button>
    <button class="play" class:on={d.playing} onclick={() => togglePlay(deck)} disabled={!d.loaded} title="Play / pause">
      {d.playing ? "❚❚" : "▶"}
    </button>
    {#if variant === "full"}
      <div class="pads">
        {#each hotCues as hc, slot (slot)}
          <button
            class="pad"
            disabled={!hc}
            style={hc ? `--pad: ${css(hc.color, "#3ddc84")}` : ""}
            onclick={() => hc && hotCue(deck, hc.position_ms)}
            title={hc ? `${String.fromCharCode(65 + slot)}${hc.name ? `: ${hc.name}` : ""} (${fmt(hc.position_ms)})` : "No hot cue"}
          >
            {String.fromCharCode(65 + slot)}
          </button>
        {/each}
      </div>
    {/if}
    <div class="right">
      {#if variant === "full"}
        <button class="small" onclick={() => (zoom = Math.min(16, zoom * 2))} title="Zoom out">−</button>
        <button class="small" onclick={() => (zoom = Math.max(1, zoom / 2))} title="Zoom in">+</button>
      {/if}
      <label class="vol" title="Volume">
        Vol
        <input type="range" min="0" max="1" step="0.01" value={d.volume} oninput={(e) => setVolume(deck, +e.currentTarget.value)} />
      </label>
    </div>
  </div>
</div>

<style>
  .deck {
    display: grid;
    grid-template-rows: auto 88px 26px auto;
    gap: 6px;
    padding: 8px 12px 10px;
    font-size: 13px;
    flex: none;
  }
  .deck.empty {
    grid-template-rows: auto;
  }
  .deck.half {
    grid-template-rows: auto 64px 20px auto;
    padding-top: 6px;
  }
  .deck.half + :global(.deck) {
    border-top: 1px solid var(--border);
  }
  /* Simple player: info, overview and transport in one compact block. */
  .deck.simple {
    grid-template-rows: auto 22px auto;
    gap: 4px;
    padding: 6px 12px 8px;
  }
  .deck.simple .controls button.cue,
  .deck.simple .controls button.play {
    height: 28px;
  }
  canvas.wave {
    cursor: grab;
  }
  canvas.wave.grabbing {
    cursor: grabbing;
  }
  .load {
    margin-left: auto;
    flex: none;
    font: inherit;
    font-size: 12px;
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 2px 10px;
    cursor: pointer;
  }
  .load:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .deck.empty canvas,
  .deck.empty .controls {
    display: none;
  }
  .info {
    display: flex;
    align-items: baseline;
    gap: 14px;
    min-width: 0;
  }
  .letter {
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 4px;
    padding: 0 6px;
    font-weight: 700;
    font-size: 12px;
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .stat {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .time {
    min-width: 130px;
    text-align: right;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  canvas {
    width: 100%;
    height: 100%;
    display: block;
    background: var(--bg);
    border-radius: 6px;
    cursor: pointer;
  }
  .controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .controls button {
    font: inherit;
    border-radius: 6px;
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
  }
  .controls button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .cue {
    width: 52px;
    height: 34px;
    font-weight: 700 !important;
    color: #ffb454 !important;
    border-color: #ffb454 !important;
  }
  .play {
    width: 52px;
    height: 34px;
    font-size: 15px !important;
    color: var(--ok) !important;
    border-color: var(--ok) !important;
  }
  .play.on {
    background: var(--ok-bg) !important;
  }
  .pads {
    display: flex;
    gap: 4px;
    margin-left: 8px;
  }
  .pad {
    width: 30px;
    height: 30px;
    font-weight: 700 !important;
    font-size: 12px !important;
  }
  .pad:not(:disabled) {
    background: var(--pad) !important;
    color: #000 !important;
    border-color: transparent !important;
  }
  .right {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .small {
    width: 26px;
    height: 26px;
  }
  .vol {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
    margin-left: 8px;
  }
  .vol input {
    width: 100px;
  }
</style>
