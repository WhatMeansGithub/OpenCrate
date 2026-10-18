// Player state shared by the deck panel and the track list. The audio
// itself plays in the Rust engine; this mirrors each deck's state, polling
// it while something plays and extrapolating between polls for smooth
// drawing.
import {
  deckLoad,
  deckPause,
  deckPlay,
  deckSeek,
  deckSetVolume,
  decksState,
  type BeatMarker,
  type DeckLoaded,
  type WaveformStyle,
} from "$lib/api";

export const DETAIL_PER_SECOND = 150;

export interface DeckView {
  loading: boolean;
  error: string;
  loaded: DeckLoaded | null;
  playing: boolean;
  /** Last position reported by the engine, and when (performance.now()). */
  positionMs: number;
  polledAt: number;
  /** Where Cue returns to (CDJ-style). */
  cueMs: number;
  volume: number;
}

function emptyDeck(): DeckView {
  return { loading: false, error: "", loaded: null, playing: false, positionMs: 0, polledAt: 0, cueMs: 0, volume: 1 };
}

export const decks = $state<DeckView[]>([emptyDeck(), emptyDeck()]);

/** Display options shared by all decks (from Settings). */
export const view = $state({ waveformStyle: "blue" as WaveformStyle });

/** The deck's position right now, extrapolated since the last poll. */
export function livePosition(d: DeckView, now = performance.now()): number {
  if (!d.loaded) return 0;
  const p = d.playing ? d.positionMs + (now - d.polledAt) : d.positionMs;
  return Math.min(p, d.loaded.duration_ms);
}

let polling: ReturnType<typeof setInterval> | undefined;

async function poll() {
  try {
    const states = await decksState();
    const now = performance.now();
    states.forEach((s, i) => {
      const d = decks[i];
      if (!d) return;
      d.playing = s.playing;
      d.positionMs = s.position_ms;
      d.polledAt = now;
    });
    if (!decks.some((d) => d.playing)) stopPolling();
  } catch {
    stopPolling();
  }
}
function startPolling() {
  if (!polling) polling = setInterval(poll, 50);
}
function stopPolling() {
  clearInterval(polling);
  polling = undefined;
}

/** Where the sound starts (CDJ/Rekordbox "auto cue"): the first moment the
 * level rises above roughly -36 dB of the track's peak. */
export function autoCueMs(detail: number[]): number {
  const threshold = 4; // of 255
  const i = detail.findIndex((v) => v >= threshold);
  return i <= 0 ? 0 : ((i - 1) / DETAIL_PER_SECOND) * 1000;
}

/** The beat nearest to `ms` if one is within `maxMs`, else `ms`. */
export function snapToBeat(grid: BeatMarker[], ms: number, maxMs = 120): number {
  let best = ms;
  let bestDist = maxMs;
  grid.forEach((m, k) => {
    const step = 60000 / m.bpm;
    const end = k + 1 < grid.length ? grid[k + 1].position_ms : Infinity;
    const n = Math.round((ms - m.position_ms) / step);
    const t = m.position_ms + n * step;
    if (t >= m.position_ms && t < end && Math.abs(t - ms) <= bestDist) {
      best = t;
      bestDist = Math.abs(t - ms);
    }
  });
  return best;
}

/** Load a track into a deck, cued at its first memory cue, or where the
 * sound starts (snapped to a nearby beat) if it has none. */
export async function load(deck: number, trackId: number) {
  const d = decks[deck];
  d.loading = true;
  d.error = "";
  try {
    const loaded = await deckLoad(deck, trackId);
    const firstMemory = loaded.track.cues.find((c) => c.slot === null);
    d.loaded = loaded;
    d.playing = false;
    d.cueMs = firstMemory?.position_ms ?? snapToBeat(loaded.track.beatgrid, autoCueMs(loaded.detail));
    d.positionMs = d.cueMs;
    d.polledAt = performance.now();
    await deckSeek(deck, d.cueMs);
    await deckSetVolume(deck, d.volume);
  } catch (e) {
    d.error = String(e);
  } finally {
    d.loading = false;
  }
}

export async function play(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  await deckPlay(deck);
  d.playing = true;
  d.polledAt = performance.now();
  startPolling();
}

export async function pause(deck: number) {
  const d = decks[deck];
  d.positionMs = livePosition(d);
  d.playing = false;
  await deckPause(deck);
  await poll();
}

export async function togglePlay(deck: number) {
  return decks[deck].playing ? pause(deck) : play(deck);
}

export async function seek(deck: number, ms: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  const clamped = Math.max(0, Math.min(ms, d.loaded.duration_ms));
  d.positionMs = clamped;
  d.polledAt = performance.now();
  await deckSeek(deck, clamped);
}

/** CDJ-style Cue: while playing, go back to the cue point and stop; while
 * stopped away from it, set a new cue point here. */
export async function cue(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  if (d.playing) {
    await pause(deck);
    await seek(deck, d.cueMs);
  } else {
    const here = livePosition(d);
    if (Math.abs(here - d.cueMs) > 5) d.cueMs = here;
    else await seek(deck, d.cueMs);
  }
}

/** Hot cue: jump there; keeps playing if it was playing. */
export async function hotCue(deck: number, ms: number) {
  await seek(deck, ms);
}

export async function setVolume(deck: number, volume: number) {
  decks[deck].volume = volume;
  await deckSetVolume(deck, volume);
}
