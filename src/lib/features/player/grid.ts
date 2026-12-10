// A beatgrid as a list of beats (time + which beat of the bar), to show loop
// lengths and the grid's tempo. The decks' rules and grid editing are in
// Rust (krate_core::deck::grid, which does the same).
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
