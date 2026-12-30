// Fast waveform drawing. The waveform is drawn once into image tiles (per
// zoom level, style and size) and each frame only copies the visible part,
// so playing two decks costs a few image copies per frame instead of
// thousands of individual drawing calls.
//
// All data here is plain (non-reactive) and typed arrays: reading from
// Svelte's reactive state in a per-pixel loop is far too slow.
import type { WaveformStyle } from "$lib/api";
import { WAVE_BLUE, WAVE_RGB_WEIGHT, WAVE_TRI } from "$lib/waveformColors";
import type { BeatMarker, Cue, Loop } from "$lib/features/player/api";

export const DETAIL_PER_SECOND = 150;

/** A loaded track's drawing data. */
export interface WaveData {
  durationMs: number;
  detail: Uint8Array;
  bands: [Uint8Array, Uint8Array, Uint8Array];
  cues: Cue[];
  loops: Loop[];
  beatgrid: BeatMarker[];
}

/** The deck's own loop: playing it (`on`) or ready for RELOOP; and a
 * pending LOOP IN point. */
export interface ActiveLoop {
  loop: { start: number; end: number } | null;
  on: boolean;
  inMs: number | null;
}

const LOOP_ON = "#3ddc84";

export interface Colors {
  text: string;
  muted: string;
  bg: string;
}

/** Theme colours, read from CSS only when the theme changes. */
let colorCache: Colors | null = null;
export function themeColors(): Colors {
  if (!colorCache) {
    const cs = getComputedStyle(document.documentElement);
    colorCache = {
      text: cs.getPropertyValue("--text").trim() || "#fff",
      muted: cs.getPropertyValue("--muted").trim() || "#888",
      bg: cs.getPropertyValue("--bg").trim() || "#000",
    };
  }
  return colorCache;
}
if (typeof window !== "undefined") {
  new MutationObserver(() => (colorCache = null)).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme"],
  });
}

const BLUE = WAVE_BLUE;
const TRI = WAVE_TRI; // bass, mids, highs
const RGB_WEIGHT = WAVE_RGB_WEIGHT;

/** Column heights (0-1) for `n` pixels: the overall level and each band.
 * Where a pixel covers less than one waveform value (zoomed in), values
 * are blended between neighbours instead of stepping; where it covers
 * several, their peak is used, or with `average` their mean (the whole-track
 * overview: a pixel there covers seconds, so every kick would reach the top
 * and the track would look like a solid block). A light smoothing pass
 * softens the edge. */
function columns(data: WaveData, n: number, indexAt: (x: number) => number, average = false) {
  const { detail, bands } = data;
  const out = [new Float32Array(n), new Float32Array(n), new Float32Array(n), new Float32Array(n)];
  const sources = [detail, bands[0], bands[1], bands[2]];
  const len = detail.length;
  for (let x = 0; x < n; x++) {
    const a = indexAt(x);
    const b = indexAt(x + 1);
    if (b < 0 || a >= len) continue;
    for (let s = 0; s < 4; s++) {
      const src = sources[s];
      let v: number;
      if (b - a < 1) {
        // Blend between the two nearest values.
        const c = Math.max(0, Math.min(len - 1, (a + b) / 2));
        const i = Math.floor(c);
        const f = c - i;
        v = src[i] * (1 - f) + (src[Math.min(len - 1, i + 1)] ?? 0) * f;
      } else {
        const from = Math.max(0, Math.floor(a));
        const to = Math.min(len, Math.ceil(b));
        v = 0;
        if (average) {
          for (let i = from; i < to; i++) v += src[i];
          v /= Math.max(1, to - from);
        } else {
          for (let i = from; i < to; i++) if (src[i] > v) v = src[i];
        }
      }
      out[s][x] = v / 255;
    }
  }
  if (average) {
    // Averages are lower than peaks: the loudest column fills the height
    // again, all four on one scale so the bands keep their balance.
    const top = out[0].reduce((m, v) => Math.max(m, v), 0);
    if (top > 0) for (const arr of out) for (let x = 0; x < n; x++) arr[x] = Math.min(1, arr[x] / top);
  }
  for (const arr of out) {
    let prev = arr[0];
    for (let x = 1; x < n - 1; x++) {
      const cur = arr[x];
      arr[x] = prev * 0.25 + cur * 0.5 + arr[x + 1] * 0.25;
      prev = cur;
    }
  }
  return out;
}

/** Fill a mirrored shape whose half-height at column x is `heights[x] * half`. */
function fillShape(ctx: CanvasRenderingContext2D, heights: Float32Array, mid: number, half: number) {
  const n = heights.length;
  ctx.beginPath();
  ctx.moveTo(0, mid);
  for (let x = 0; x < n; x++) ctx.lineTo(x + 0.5, mid - heights[x] * half);
  ctx.lineTo(n, mid);
  for (let x = n - 1; x >= 0; x--) ctx.lineTo(x + 0.5, mid + heights[x] * half);
  ctx.closePath();
  ctx.fill();
}

/** Draw `n` columns of waveform (in device pixels) in the given style. */
function drawColumns(
  ctx: CanvasRenderingContext2D,
  data: WaveData,
  style: WaveformStyle,
  n: number,
  indexAt: (x: number) => number,
  mid: number,
  half: number,
  average = false,
) {
  const [v, bass, mids, highs] = columns(data, n, indexAt, average);
  if (style === "blue") {
    ctx.fillStyle = BLUE;
    fillShape(ctx, v, mid, half);
  } else if (style === "triband") {
    // Same outline as the other styles, shared by the bands in proportion
    // to their level: bass behind, highs in front.
    const share = [new Float32Array(n), new Float32Array(n), new Float32Array(n)];
    for (let x = 0; x < n; x++) {
      const top = Math.max(bass[x], mids[x], highs[x], 1e-6);
      share[0][x] = (bass[x] / top) * v[x];
      share[1][x] = (mids[x] / top) * v[x];
      share[2][x] = (highs[x] / top) * v[x];
    }
    for (let b = 0; b < 3; b++) {
      ctx.fillStyle = TRI[b];
      fillShape(ctx, share[b], mid, half);
    }
  } else {
    // RGB: colour per column (red = bass, green = mids, blue = highs).
    for (let x = 0; x < n; x++) {
      const hgt = v[x] * half;
      if (hgt < 0.25) continue;
      const r = bass[x] * RGB_WEIGHT[0];
      const g = mids[x] * RGB_WEIGHT[1];
      const bl = highs[x] * RGB_WEIGHT[2];
      const m = Math.max(r, g, bl, 1e-6);
      ctx.fillStyle = `rgb(${(r / m) * 255 | 0},${(g / m) * 255 | 0},${(bl / m) * 255 | 0})`;
      ctx.fillRect(x, mid - hgt, 1, hgt * 2);
    }
  }
}

const TILE = 1024; // CSS pixels per tile

/** Scrolling waveform for one deck, with a tile cache. */
export class WaveRenderer {
  private tiles = new Map<number, HTMLCanvasElement>();
  private key = "";

  constructor(private data: WaveData) {}

  private tile(k: number, pxPerSec: number, h: number, ratio: number, style: WaveformStyle) {
    let c = this.tiles.get(k);
    if (c) return c;
    c = document.createElement("canvas");
    c.width = Math.round(TILE * ratio);
    c.height = Math.round(h * ratio);
    const ctx = c.getContext("2d")!;
    // Drawn in device pixels: one column per physical pixel.
    const perPx = DETAIL_PER_SECOND / (pxPerSec * ratio);
    const start = k * TILE * ratio;
    drawColumns(ctx, this.data, style, c.width, (x) => (start + x) * perPx, c.height / 2, c.height / 2 - 3 * ratio);
    this.tiles.set(k, c);
    return c;
  }

  /** Draw the window around `posMs` (seconds visible each side: `zoom`).
   * `tempo` stretches the picture so that it scrolls at real time: two
   * decks at the same BPM show their beats the same distance apart. */
  draw(
    ctx: CanvasRenderingContext2D,
    w: number,
    h: number,
    ratio: number,
    posMs: number,
    zoom: number,
    style: WaveformStyle,
    cueMs: number,
    tempo = 1,
    active: ActiveLoop | null = null,
  ) {
    const pxPerSec = w / (zoom * 2);
    const key = `${pxPerSec.toFixed(3)}|${h}|${ratio}|${style}`;
    if (key !== this.key) {
      this.tiles.clear();
      this.key = key;
    }
    const colors = themeColors();
    // Tiles are drawn at normal speed and squeezed when copied.
    const scale = 1 / tempo;
    const trackPxPerSec = pxPerSec * scale;
    const tileW = TILE * scale;
    // Track pixel at the left edge of the view, on a whole device pixel so
    // tiles are copied without resampling blur (at 0 % tempo).
    const left = Math.round(((posMs / 1000) * trackPxPerSec - w / 2) * ratio) / ratio;
    const first = Math.floor(left / tileW);
    const last = Math.floor((left + w) / tileW);
    const trackPx = (this.data.durationMs / 1000) * trackPxPerSec;
    ctx.imageSmoothingQuality = "high";
    for (let k = Math.max(0, first); k <= last && k * tileW < trackPx; k++) {
      const t = this.tile(k, pxPerSec, h, ratio, style);
      ctx.drawImage(t, k * tileW - left, 0, tileW, h);
    }
    // Dim the part already played.
    ctx.fillStyle = colors.bg;
    ctx.globalAlpha = 0.45;
    ctx.fillRect(0, 0, w / 2, h);
    ctx.globalAlpha = 1;

    const xOf = (ms: number) => (ms / 1000) * trackPxPerSec - left;
    const fromMs = posMs - zoom * 1000 * tempo;
    const toMs = posMs + zoom * 1000 * tempo;

    for (const l of this.data.loops) {
      if (l.end_ms < fromMs || l.start_ms > toMs) continue;
      ctx.fillStyle = l.color ? `rgb(${l.color.r},${l.color.g},${l.color.b})` : "#ffb454";
      ctx.globalAlpha = 0.18;
      ctx.fillRect(xOf(l.start_ms), 0, xOf(l.end_ms) - xOf(l.start_ms), h);
      ctx.globalAlpha = 1;
    }
    if (active?.loop) {
      const x0 = xOf(active.loop.start);
      const x1 = xOf(active.loop.end);
      ctx.fillStyle = active.on ? LOOP_ON : colors.muted;
      ctx.globalAlpha = active.on ? 0.22 : 0.12;
      ctx.fillRect(x0, 0, x1 - x0, h);
      ctx.globalAlpha = 1;
      ctx.fillRect(Math.round(x0), 0, 2, h);
      ctx.fillRect(Math.round(x1) - 2, 0, 2, h);
    }
    if (active?.inMs != null) {
      ctx.fillStyle = LOOP_ON;
      ctx.fillRect(Math.round(xOf(active.inMs)), 0, 2, h);
    }
    drawBeats(ctx, this.data.beatgrid, fromMs, toMs, xOf, h, colors);
    for (const c of this.data.cues) {
      if (c.position_ms < fromMs - 1000 || c.position_ms > toMs) continue;
      drawCue(ctx, c, xOf(c.position_ms), h);
    }
    // The deck's cue point.
    const cx = xOf(cueMs);
    ctx.fillStyle = "#ffb454";
    ctx.beginPath();
    ctx.moveTo(cx - 5, h);
    ctx.lineTo(cx + 5, h);
    ctx.lineTo(cx, h - 7);
    ctx.fill();
    // Playhead.
    ctx.fillStyle = colors.text;
    ctx.fillRect(Math.round(w / 2) - 1, 0, 2, h);
  }
}

function drawBeats(
  ctx: CanvasRenderingContext2D,
  grid: BeatMarker[],
  fromMs: number,
  toMs: number,
  xOf: (ms: number) => number,
  h: number,
  colors: Colors,
) {
  ctx.lineWidth = 1;
  for (let k = 0; k < grid.length; k++) {
    const m = grid[k];
    const end = k + 1 < grid.length ? grid[k + 1].position_ms : Infinity;
    const step = 60000 / m.bpm;
    let n = Math.max(0, Math.ceil((fromMs - m.position_ms) / step));
    for (; ; n++) {
      const t = m.position_ms + n * step;
      // A beat within a quarter beat of the next marker is that marker's
      // (grids whose tempo doesn't quite reach it): not drawn twice.
      if (t >= end - step * 0.25 || t > toMs) break;
      const bar = (m.beat_number - 1 + n) % m.beats_per_bar === 0;
      const x = Math.round(xOf(t)) + 0.5;
      if (bar) {
        // Downbeats (beat 1 of a bar) stand out, as in Rekordbox: a solid
        // red line with a small marker at the top.
        ctx.globalAlpha = 0.9;
        ctx.strokeStyle = DOWNBEAT;
        ctx.fillStyle = DOWNBEAT;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.moveTo(x, 0);
        ctx.lineTo(x, h);
        ctx.stroke();
        ctx.beginPath();
        ctx.moveTo(x - 4, 0);
        ctx.lineTo(x + 4, 0);
        ctx.lineTo(x, 6);
        ctx.fill();
        ctx.lineWidth = 1;
        continue;
      }
      ctx.strokeStyle = colors.muted;
      ctx.globalAlpha = 0.3;
      ctx.beginPath();
      {
        ctx.moveTo(x, 0);
        ctx.lineTo(x, 8);
        ctx.moveTo(x, h - 8);
        ctx.lineTo(x, h);
      }
      ctx.stroke();
    }
  }
  ctx.globalAlpha = 1;
}

/** Downbeat lines in the waveforms (readable on every theme's dark wave background). */
const DOWNBEAT = "#ff4d4d";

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
  ctx.fillStyle = c.color ? `rgb(${c.color.r},${c.color.g},${c.color.b})` : "#3ddc84";
  ctx.fillRect(Math.round(x), 0, 1, h);
  ctx.fillRect(Math.round(x), 0, 13, 12);
  ctx.fillStyle = "#000";
  ctx.font = "bold 9px system-ui, sans-serif";
  ctx.fillText(String.fromCharCode(65 + c.slot), Math.round(x) + 3, 9);
}

/** The whole-track overview, drawn once into an image. */
export class OverviewRenderer {
  private image: HTMLCanvasElement | null = null;
  private key = "";

  constructor(private data: WaveData) {}

  /** `rev` changes when the cues were edited (redraws the markers). */
  draw(
    ctx: CanvasRenderingContext2D,
    w: number,
    h: number,
    ratio: number,
    posMs: number,
    style: WaveformStyle,
    rev = 0,
    active: ActiveLoop | null = null,
  ) {
    const key = `${w}|${h}|${ratio}|${style}|${rev}`;
    if (!this.image || key !== this.key) {
      const c = document.createElement("canvas");
      c.width = Math.round(w * ratio);
      c.height = Math.round(h * ratio);
      const octx = c.getContext("2d")!;
      const perPx = this.data.detail.length / c.width;
      drawColumns(octx, this.data, style, c.width, (x) => x * perPx, c.height / 2, c.height / 2 - ratio, true);
      octx.scale(ratio, ratio);
      for (const cue of this.data.cues) {
        const x = (cue.position_ms / this.data.durationMs) * w;
        octx.fillStyle = cue.slot === null ? "#ff5050" : cue.color ? `rgb(${cue.color.r},${cue.color.g},${cue.color.b})` : "#3ddc84";
        octx.fillRect(x - 1, cue.slot === null ? h - 4 : 0, 2, 4);
      }
      // Saved loops: a bar along the bottom.
      for (const l of this.data.loops) {
        const x0 = (l.start_ms / this.data.durationMs) * w;
        const x1 = (l.end_ms / this.data.durationMs) * w;
        octx.fillStyle = l.color ? `rgb(${l.color.r},${l.color.g},${l.color.b})` : "#ffb454";
        octx.fillRect(x0, h - 3, Math.max(2, x1 - x0), 3);
      }
      this.image = c;
      this.key = key;
    }
    ctx.drawImage(this.image, 0, 0, w, h);
    const colors = themeColors();
    const played = (posMs / this.data.durationMs) * w;
    ctx.fillStyle = colors.bg;
    ctx.globalAlpha = 0.5;
    ctx.fillRect(0, 0, played, h);
    if (active?.loop) {
      const x0 = (active.loop.start / this.data.durationMs) * w;
      const x1 = (active.loop.end / this.data.durationMs) * w;
      ctx.fillStyle = active.on ? LOOP_ON : colors.muted;
      ctx.globalAlpha = active.on ? 0.45 : 0.25;
      ctx.fillRect(x0, 0, Math.max(2, x1 - x0), h);
    }
    ctx.globalAlpha = 1;
    ctx.fillStyle = colors.text;
    ctx.fillRect(Math.round(played) - 1, 0, 2, h);
  }
}

/** Size a canvas to its element at the screen's pixel density; returns a
 * context scaled to CSS pixels, cleared. */
export function prepareCanvas(canvas: HTMLCanvasElement) {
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
  return { ctx, w, h, ratio };
}
