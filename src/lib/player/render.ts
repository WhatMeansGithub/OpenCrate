// Fast waveform drawing. The waveform is drawn once into image tiles (per
// zoom level, style and size) and each frame only copies the visible part,
// so playing two decks costs a few image copies per frame instead of
// thousands of individual drawing calls.
//
// All data here is plain (non-reactive) and typed arrays: reading from
// Svelte's reactive state in a per-pixel loop is far too slow.
import type { BeatMarker, Cue, Loop, WaveformStyle } from "$lib/api";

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

const BLUE = "#2f8fff";
const TRI = ["#1f5fe0", "#ff9a1f", "#f2f2f2"]; // bass, mids, highs
const RGB_WEIGHT = [1, 1.2, 1.8];

/** Draw waveform columns for detail indices [from, to) per pixel. */
function drawColumns(
  ctx: CanvasRenderingContext2D,
  data: WaveData,
  style: WaveformStyle,
  columns: number,
  indexAt: (x: number) => number,
  mid: number,
  half: number,
) {
  const { detail, bands } = data;
  const band = [0, 0, 0];
  if (style === "blue") ctx.fillStyle = BLUE;
  for (let x = 0; x < columns; x++) {
    const i0 = Math.max(0, Math.floor(indexAt(x)));
    const i1 = Math.min(detail.length, Math.max(i0 + 1, Math.floor(indexAt(x + 1))));
    if (i0 >= i1) continue;
    let v = 0;
    band[0] = band[1] = band[2] = 0;
    for (let i = i0; i < i1; i++) {
      if (detail[i] > v) v = detail[i];
      if (bands[0][i] > band[0]) band[0] = bands[0][i];
      if (bands[1][i] > band[1]) band[1] = bands[1][i];
      if (bands[2][i] > band[2]) band[2] = bands[2][i];
    }
    if (v === 0) continue;
    const outer = (v / 255) * half;
    if (style === "triband") {
      // Same outline as the other styles; bands share it by level, the
      // largest drawn first so every band stays visible.
      const top = Math.max(band[0], band[1], band[2], 1);
      const order = [0, 1, 2].sort((a, b) => band[b] - band[a]);
      for (const b of order) {
        const hgt = (band[b] / top) * outer;
        if (hgt <= 0) continue;
        ctx.fillStyle = TRI[b];
        ctx.fillRect(x, mid - hgt, 1, hgt * 2);
      }
    } else {
      if (style === "rgb") {
        const r = band[0] * RGB_WEIGHT[0];
        const g = band[1] * RGB_WEIGHT[1];
        const bl = band[2] * RGB_WEIGHT[2];
        const m = Math.max(r, g, bl, 1);
        ctx.fillStyle = `rgb(${(r / m) * 255 | 0},${(g / m) * 255 | 0},${(bl / m) * 255 | 0})`;
      }
      ctx.fillRect(x, mid - outer, 1, outer * 2);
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
    ctx.scale(ratio, ratio);
    const perPx = DETAIL_PER_SECOND / pxPerSec;
    const start = k * TILE;
    drawColumns(ctx, this.data, style, TILE, (x) => (start + x) * perPx, h / 2, h / 2 - 3);
    this.tiles.set(k, c);
    return c;
  }

  /** Draw the window around `posMs` (seconds visible each side: `zoom`). */
  draw(
    ctx: CanvasRenderingContext2D,
    w: number,
    h: number,
    ratio: number,
    posMs: number,
    zoom: number,
    style: WaveformStyle,
    cueMs: number,
  ) {
    const pxPerSec = w / (zoom * 2);
    const key = `${pxPerSec.toFixed(3)}|${h}|${ratio}|${style}`;
    if (key !== this.key) {
      this.tiles.clear();
      this.key = key;
    }
    const colors = themeColors();
    // Track pixel at the left edge of the view.
    const left = (posMs / 1000) * pxPerSec - w / 2;
    const first = Math.floor(left / TILE);
    const last = Math.floor((left + w) / TILE);
    const trackPx = (this.data.durationMs / 1000) * pxPerSec;
    for (let k = Math.max(0, first); k <= last && k * TILE < trackPx; k++) {
      const t = this.tile(k, pxPerSec, h, ratio, style);
      ctx.drawImage(t, k * TILE - left, 0, TILE, h);
    }
    // Dim the part already played.
    ctx.fillStyle = colors.bg;
    ctx.globalAlpha = 0.45;
    ctx.fillRect(0, 0, w / 2, h);
    ctx.globalAlpha = 1;

    const xOf = (ms: number) => (ms / 1000) * pxPerSec - left;
    const fromMs = posMs - zoom * 1000;
    const toMs = posMs + zoom * 1000;

    for (const l of this.data.loops) {
      if (l.end_ms < fromMs || l.start_ms > toMs) continue;
      ctx.fillStyle = l.color ? `rgb(${l.color.r},${l.color.g},${l.color.b})` : "#ffb454";
      ctx.globalAlpha = 0.18;
      ctx.fillRect(xOf(l.start_ms), 0, xOf(l.end_ms) - xOf(l.start_ms), h);
      ctx.globalAlpha = 1;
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
      if (t >= end || t > toMs) break;
      const bar = (m.beat_number - 1 + n) % m.beats_per_bar === 0;
      const x = Math.round(xOf(t)) + 0.5;
      ctx.strokeStyle = bar ? colors.text : colors.muted;
      ctx.globalAlpha = bar ? 0.6 : 0.3;
      ctx.beginPath();
      if (bar) {
        ctx.moveTo(x, 0);
        ctx.lineTo(x, h);
      } else {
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

  draw(ctx: CanvasRenderingContext2D, w: number, h: number, ratio: number, posMs: number, style: WaveformStyle) {
    const key = `${w}|${h}|${ratio}|${style}`;
    if (!this.image || key !== this.key) {
      const c = document.createElement("canvas");
      c.width = Math.round(w * ratio);
      c.height = Math.round(h * ratio);
      const octx = c.getContext("2d")!;
      octx.scale(ratio, ratio);
      const perPx = this.data.detail.length / w;
      drawColumns(octx, this.data, style, w, (x) => x * perPx, h / 2, h / 2 - 1);
      for (const cue of this.data.cues) {
        const x = (cue.position_ms / this.data.durationMs) * w;
        octx.fillStyle = cue.slot === null ? "#ff5050" : cue.color ? `rgb(${cue.color.r},${cue.color.g},${cue.color.b})` : "#3ddc84";
        octx.fillRect(x - 1, cue.slot === null ? h - 4 : 0, 2, 4);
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
