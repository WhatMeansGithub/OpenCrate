// Player state shared by the deck panel and the track list. The audio
// itself plays in the Rust engine; this mirrors each deck's state, polling
// it while something plays and extrapolating between polls for smooth
// drawing.
import { ask } from "@tauri-apps/plugin-dialog";
import {
  deckLoad,
  getSettings,
  setSettings,
  deckPause,
  deckPlay,
  deckScratchEnd,
  deckScratchMove,
  deckScratchStart,
  deckSeek,
  deckSetVolume,
  decksState,
  type BeatMarker,
  type PlaybackTrack,
  type PlayerLayout,
  type WaveformStyle,
} from "$lib/api";

import { DETAIL_PER_SECOND, type WaveData } from "./render";

export { DETAIL_PER_SECOND };

/** Per deck: the heavy drawing data, kept out of reactive state (see
 * render.ts). `DeckView.version` changes whenever this does. */
export const waveData: (WaveData | null)[] = [null, null];

export interface DeckView {
  loading: boolean;
  error: string;
  loaded: { track: PlaybackTrack; duration_ms: number } | null;
  /** Bumped on every load, so views know `waveData` changed. */
  version: number;
  /** Seconds visible on each side of the playhead. */
  zoom: number;
  playing: boolean;
  /** Last position reported by the engine, and when (performance.now()). */
  positionMs: number;
  polledAt: number;
  /** Where Cue returns to (CDJ-style). */
  cueMs: number;
  volume: number;
  /** CUE held at the cue point: playing until released. */
  previewing: boolean;
  /** Play was pressed while previewing: keep playing after release. */
  keepPlaying: boolean;
  /** Hand on the waveform ("record"). */
  scratching: boolean;
}

function emptyDeck(): DeckView {
  return {
    loading: false,
    error: "",
    loaded: null,
    version: 0,
    zoom: 4,
    playing: false,
    positionMs: 0,
    polledAt: 0,
    cueMs: 0,
    volume: 1,
    previewing: false,
    keepPlaying: false,
    scratching: false,
  };
}

export const decks = $state<DeckView[]>([emptyDeck(), emptyDeck()]);

/** Display options shared by all decks (from Settings). */
export const view = $state({
  waveformStyle: "blue" as WaveformStyle,
  layout: "single" as PlayerLayout,
  /** The track selected in the track list (for "Load" buttons). */
  selectedTrackId: null as number | null,
});

/** Drag-and-drop type for tracks dragged from the track list. */
export const TRACK_MIME = "application/x-krate-track";

/** Switch the player layout and remember it. */
export async function setLayout(layout: PlayerLayout) {
  view.layout = layout;
  try {
    const s = await getSettings();
    await setSettings({ ...s, player_layout: layout });
  } catch {
    // Still switched for this session.
  }
}

/** Load a track the user asked for into `deck`: shows deck B if needed,
 * and asks before replacing a track that's playing. */
export async function loadInto(deck: number, trackId: number) {
  if (deck === 1 && view.layout !== "double") await setLayout("double");
  const d = decks[deck];
  if (d.playing) {
    const ok = await ask(`Deck ${String.fromCharCode(65 + deck)} is playing "${d.loaded?.track.title ?? ""}". Replace it?`, {
      title: "Load into a playing deck?",
      kind: "warning",
      okLabel: "Load",
    });
    if (!ok) return;
  }
  return load(deck, trackId);
}

/** Load into the first deck that isn't playing (deck A in 1-deck modes). */
export function loadAuto(trackId: number) {
  const deck = view.layout === "double" && decks[0].playing && !decks[1].playing ? 1 : 0;
  return loadInto(deck, trackId);
}

/** The deck's position right now, extrapolated since the last poll. */
export function livePosition(d: DeckView, now = performance.now()): number {
  if (!d.loaded) return 0;
  const p = d.playing && !d.scratching ? d.positionMs + (now - d.polledAt) : d.positionMs;
  return Math.min(p, d.loaded.duration_ms);
}

let polling: ReturnType<typeof setInterval> | undefined;

async function poll() {
  try {
    const states = await decksState();
    const now = performance.now();
    states.forEach((s, i) => {
      const d = decks[i];
      if (!d || d.scratching) return;
      d.playing = s.playing;
      d.positionMs = s.position_ms;
      d.polledAt = now;
    });
    if (!decks.some((d) => d.playing || d.scratching)) stopPolling();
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
export function autoCueMs(detail: ArrayLike<number>): number {
  const threshold = 4; // of 255
  let i = 0;
  while (i < detail.length && detail[i] < threshold) i++;
  if (i === detail.length) i = 0;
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
    waveData[deck] = {
      durationMs: loaded.duration_ms,
      detail: Uint8Array.from(loaded.detail),
      bands: [Uint8Array.from(loaded.bands[0]), Uint8Array.from(loaded.bands[1]), Uint8Array.from(loaded.bands[2])],
      cues: loaded.track.cues,
      loops: loaded.track.loops,
      beatgrid: loaded.track.beatgrid,
    };
    d.loaded = { track: loaded.track, duration_ms: loaded.duration_ms };
    d.version += 1;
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
  const d = decks[deck];
  if (d.previewing) {
    // Play while holding CUE: carry on playing after CUE is released.
    d.keepPlaying = true;
    return;
  }
  return d.playing ? pause(deck) : play(deck);
}

export async function seek(deck: number, ms: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  const clamped = Math.max(0, Math.min(ms, d.loaded.duration_ms));
  d.positionMs = clamped;
  d.polledAt = performance.now();
  await deckSeek(deck, clamped);
}

/** CUE pressed (CDJ-style): while playing, back to the cue point and
 * stop; stopped at the cue point, play for as long as CUE is held; stopped
 * elsewhere, make this the new cue point. */
export async function cueDown(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  if (d.playing) {
    await pause(deck);
    await seek(deck, d.cueMs);
    return;
  }
  const here = livePosition(d);
  if (Math.abs(here - d.cueMs) > 5) {
    d.cueMs = here;
    return;
  }
  d.previewing = true;
  d.keepPlaying = false;
  await play(deck);
}

/** CUE released: end a cue preview (unless Play was pressed meanwhile). */
export async function cueUp(deck: number) {
  const d = decks[deck];
  if (!d.previewing) return;
  d.previewing = false;
  if (d.keepPlaying) return;
  await pause(deck);
  await seek(deck, d.cueMs);
}

/** Hot cue: jump there and play (as on a CDJ). */
export async function hotCue(deck: number, ms: number) {
  await seek(deck, ms);
  if (!decks[deck].playing) await play(deck);
}

/** Hand on the waveform: the track follows the hand (scratching). */
export async function scratchStart(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  d.positionMs = livePosition(d);
  d.scratching = true;
  await deckScratchStart(deck);
  startPolling();
}

export async function scratchMove(deck: number, ms: number) {
  const d = decks[deck];
  if (!d.loaded || !d.scratching) return;
  d.positionMs = Math.max(0, Math.min(ms, d.loaded.duration_ms));
  d.polledAt = performance.now();
  await deckScratchMove(deck, d.positionMs);
}

/** Let go: playback carries on from here if the deck was playing. */
export async function scratchEnd(deck: number) {
  const d = decks[deck];
  if (!d.scratching) return;
  d.scratching = false;
  await deckScratchEnd(deck);
  await poll();
}

export async function setVolume(deck: number, volume: number) {
  decks[deck].volume = volume;
  await deckSetVolume(deck, volume);
}
