// Beatgrid editing. A grid is edited as a list of beats (time + which beat
// of the bar), then stored compactly again as markers: one per stretch of
// steady tempo, so a steady grid stays a single marker.
import type { BeatMarker } from "$lib/features/player/api";

export interface Beat {
  /** Position in ms. */
  t: number;
  /** Beat of the bar, 1-based (1 = downbeat). */
  n: number;
}

const BEATS_PER_BAR = 4;
const mod = (a: number, m: number) => ((a % m) + m) % m;

/** Every beat of a grid until `durationMs` (the first marker's tempo also
 * runs back to the start of the track). */
export function expandGrid(grid: BeatMarker[], durationMs: number): Beat[] {
  const markers = grid.filter((m) => m.bpm > 1).sort((a, b) => a.position_ms - b.position_ms);
  const beats: Beat[] = [];
  if (markers.length === 0) return beats;
  const first = markers[0];
  const bpb = first.beats_per_bar || BEATS_PER_BAR;
  const step0 = 60000 / first.bpm;
  const before = Math.floor(first.position_ms / step0);
  for (let k = before; k >= 1; k--) {
    beats.push({ t: first.position_ms - k * step0, n: mod(first.beat_number - 1 - k, bpb) + 1 });
  }
  markers.forEach((m, i) => {
    const step = 60000 / m.bpm;
    // Within a quarter beat of the next marker: that marker's beat (a tempo
    // that doesn't quite reach it), not a beat of its own.
    const end = i + 1 < markers.length ? markers[i + 1].position_ms - step * 0.25 : durationMs - step * 0.01;
    const per = m.beats_per_bar || BEATS_PER_BAR;
    for (let k = 0; ; k++) {
      const t = m.position_ms + k * step;
      if (t >= end) break;
      beats.push({ t, n: mod(m.beat_number - 1 + k, per) + 1 });
    }
  });
  return beats;
}

/** Beats back to markers: a new marker wherever the tempo changes. */
export function toMarkers(beats: Beat[]): BeatMarker[] {
  const out: BeatMarker[] = [];
  // The marker being extended: its first beat, step and beats so far.
  let run: { t: number; step: number; count: number } | null = null;
  for (let i = 0; i < beats.length; i++) {
    const b = beats[i];
    const next = beats[i + 1];
    const step: number = next ? next.t - b.t : (run?.step ?? 500);
    if (run) {
      run.count += 1;
      // Still on the run's tempo: this beat is where the run predicts and
      // the gap to the next one is the same (within 0.5 ms).
      if (Math.abs(run.t + run.count * run.step - b.t) < 0.5 && (!next || Math.abs(step - run.step) < 0.5)) continue;
    }
    if (step <= 0) continue;
    run = { t: b.t, step, count: 0 };
    out.push({
      position_ms: Math.round(b.t * 1000) / 1000,
      bpm: Math.round((60000 / step) * 10000) / 10000,
      beats_per_bar: BEATS_PER_BAR,
      beat_number: b.n,
    });
  }
  return out;
}

/** Index of the beat nearest to `ms` (-1 if there are none). */
export function nearestBeat(beats: Beat[], ms: number): number {
  if (beats.length === 0) return -1;
  let lo = 0;
  let hi = beats.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (beats[mid].t < ms) lo = mid + 1;
    else hi = mid;
  }
  if (lo > 0 && Math.abs(beats[lo - 1].t - ms) < Math.abs(beats[lo].t - ms)) return lo - 1;
  return lo;
}

/** Fractional beat number at `ms` (interpolated between beats,
 * extrapolated outside the grid); null without a grid. */
export function beatIndexAt(beats: Beat[], ms: number): number | null {
  if (beats.length < 2) return null;
  let k = nearestBeat(beats, ms);
  if (beats[k].t > ms) k -= 1;
  k = Math.max(0, Math.min(beats.length - 2, k));
  return k + (ms - beats[k].t) / (beats[k + 1].t - beats[k].t);
}

/** The position (ms) of fractional beat number `b` (see `beatIndexAt`). */
export function msAtBeatIndex(beats: Beat[], b: number): number {
  const k = Math.max(0, Math.min(beats.length - 2, Math.floor(b)));
  return beats[k].t + (b - k) * (beats[k + 1].t - beats[k].t);
}

/** Move the whole grid by `ms`. */
export function shiftGrid(beats: Beat[], ms: number): Beat[] {
  return beats.map((b) => ({ t: b.t + ms, n: b.n }));
}

/** Put a downbeat (beat 1) exactly at `ms`: the nearest beat moves there,
 * the grid moves with it, and bars are counted from it. */
export function setDownbeat(beats: Beat[], ms: number): Beat[] {
  const k = nearestBeat(beats, ms);
  if (k < 0) return beats;
  const d = ms - beats[k].t;
  return beats.map((b, i) => ({ t: b.t + d, n: mod(i - k, BEATS_PER_BAR) + 1 }));
}

/** A steady grid at `bpm`, anchored on the beat nearest `anchorMs` (which
 * keeps its place and bar position), covering the whole track. */
export function steadyGrid(beats: Beat[], anchorMs: number, bpm: number, durationMs: number): Beat[] {
  const k = nearestBeat(beats, anchorMs);
  const anchor = k >= 0 ? beats[k] : { t: anchorMs, n: 1 };
  const step = 60000 / bpm;
  const out: Beat[] = [];
  const first = -Math.floor(anchor.t / step);
  for (let i = first; anchor.t + i * step < durationMs; i++) {
    out.push({ t: anchor.t + i * step, n: mod(anchor.n - 1 + i, BEATS_PER_BAR) + 1 });
  }
  return out;
}

/** The grid's tempo around `ms`: from the median of up to 8 beat
 * intervals on each side, so one odd interval (a marker moved by hand)
 * doesn't change it. Matches the audio engine's sync. */
export function bpmAt(beats: Beat[], ms: number): number | null {
  const k = nearestBeat(beats, ms);
  if (k < 0 || beats.length < 2) return null;
  const lens: number[] = [];
  for (let j = Math.max(0, k - 8); j < Math.min(beats.length - 1, k + 9); j++) {
    const len = beats[j + 1].t - beats[j].t;
    if (len > 0) lens.push(len);
  }
  if (!lens.length) return null;
  lens.sort((a, b) => a - b);
  return 60000 / lens[Math.floor(lens.length / 2)];
}
