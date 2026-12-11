// Phrase maths for the tracker above the decks: where a deck is in its
// phrase, and how that sits against the tempo master's. Phrases are counted
// in beats from the grid's first downbeat. Pure: no reactive state.
import { beatIndexAt, type Beat } from "./grid";

export interface PhraseGrid {
  /** Index of the grid's first downbeat (phrases count from here). */
  origin: number;
  beatsPerBar: number;
  /** Beats in one phrase. */
  length: number;
}

const mod = (a: number, m: number) => ((a % m) + m) % m;

/** Null without a usable grid. */
export function phraseGrid(beats: Beat[], bars: number): PhraseGrid | null {
  if (beats.length < 2) return null;
  const origin = Math.max(0, beats.findIndex((b) => b.n === 1));
  const beatsPerBar = beats.reduce((most, b) => (b.n > most ? b.n : most), 1);
  return { origin, beatsPerBar, length: bars * beatsPerBar };
}

/** Beats into the current phrase at `ms` (0 .. length, fractional). */
export function phraseBeat(beats: Beat[], grid: PhraseGrid, ms: number): number {
  return mod((beatIndexAt(beats, ms) ?? 0) - grid.origin, grid.length);
}

/** The bar of the phrase, 1-based. */
export function phraseBar(grid: PhraseGrid, beat: number): number {
  // A hair before a bar line (rounding) already counts as the next bar.
  return Math.floor(mod(beat + 0.02, grid.length) / grid.beatsPerBar) + 1;
}

/** How far a deck's phrase is ahead of the master's, in beats: positive =
 * early, negative = late, the shorter way round. */
export function phraseOffset(grid: PhraseGrid, beat: number, masterBeat: number): number {
  const half = grid.length / 2;
  return mod(beat - masterBeat + half, grid.length) - half;
}

/** "✓" when the phrases start together, else "2 bars early", "3 beats late". */
export function offsetLabel(grid: PhraseGrid, offset: number): string {
  const beats = Math.round(Math.abs(offset));
  // Within a quarter beat: on it (smaller errors are the phase meter's job).
  if (Math.abs(offset) < 0.25 || beats === 0) return "✓";
  const many = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  const bars = Math.floor(beats / grid.beatsPerBar);
  const rest = beats % grid.beatsPerBar;
  const amount =
    bars === 0 ? many(rest, "beat") : rest === 0 ? many(bars, "bar") : `${many(bars, "bar")} ${many(rest, "beat")}`;
  return `${amount} ${offset > 0 ? "early" : "late"}`;
}
