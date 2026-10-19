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
  deckSetTempo,
  deckNudge,
  deckSetKeylock,
  deckSetKeyShift,
  deckSetSync,
  deckSetMaster,
  deckSetEq,
  decksState,
  mixerModels,
  type BeatMarker,
  type EqControls,
  type MixerModel,
  type PlaybackTrack,
  type PlayerLayout,
  type Settings,
  type WaveformStyle,
  trackArtwork,
} from "$lib/api";

import { DETAIL_PER_SECOND, type WaveData } from "./render";
import { shrink } from "$lib/artwork.svelte";
import { keySyncShift, parseKey, shiftKey, speedSemitones, type Key } from "./keys";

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
  /** Tempo fader: 1 = 0 %, 1.05 = +5 %. Follows the master while synced. */
  tempo: number;
  /** ± range of the tempo fader in percent. */
  tempoRange: number;
  /** Actual speed (with nudge and sync corrections), from the engine. */
  speed: number;
  /** Nudge button held: -1 slower, 1 faster. */
  nudging: number;
  /** Keylock (Master Tempo): tempo changes keep the pitch. */
  keylock: boolean;
  /** Pitch shift in semitones. */
  keyShift: number;
  keySync: boolean;
  sync: boolean;
  /** Fractional beat number at the position (from the grid). */
  beat: number | null;
  /** EQ knobs, top band first, -1..1. */
  eq: number[];
  /** Album art (object URL), once read. */
  artUrl: string | null;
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
    tempo: 1,
    tempoRange: 8,
    speed: 1,
    nudging: 0,
    keylock: false,
    keyShift: 0,
    keySync: false,
    sync: false,
    beat: null,
    eq: [0, 0, 0, 0],
    artUrl: null,
  };
}

export const decks = $state<DeckView[]>([emptyDeck(), emptyDeck()]);

/** Display options shared by all decks (from Settings). */
export const view = $state({
  waveformStyle: "blue" as WaveformStyle,
  layout: "single" as PlayerLayout,
  /** The track selected in the track list (for "Load" buttons). */
  selectedTrackId: null as number | null,
  /** Tempo master (null = none yet). */
  master: null as number | null,
  eqControls: "knobs" as EqControls,
  mixerModel: "djm-900nxs2",
  models: [] as MixerModel[],
  /** Player collapsed to one line. */
  minimized: false,
  /** Minimize while another screen than the library is open. */
  minimizeElsewhere: false,
  /** Album art in the track list and on decks. */
  showArtwork: true,
  /** Track list row height (Settings → Appearance). */
  rowHeight: 24,
});

/** The EQ model the decks use (null until loaded). */
export function currentModel(): MixerModel | null {
  return view.models.find((m) => m.id === view.mixerModel) ?? view.models[0] ?? null;
}

/** Load the mixer settings and models (once, when the player appears). */
export async function initMixer() {
  try {
    const [s, models] = await Promise.all([getSettings(), mixerModels()]);
    view.models = models;
    view.eqControls = s.eq_controls;
    view.showArtwork = s.show_artwork;
    view.rowHeight = s.row_height;
    view.mixerModel = s.mixer_model;
  } catch {
    // Defaults stay.
  }
}

/** Drag-and-drop type for tracks dragged from the track list. */
export const TRACK_MIME = "application/x-krate-track";

/** Save some settings (merged into the current ones). */
export async function saveSettings(patch: Partial<Settings>) {
  try {
    const s = await getSettings();
    await setSettings({ ...s, ...patch });
  } catch {
    // Still applies for this session.
  }
}

/** Switch the player layout and remember it. */
export async function setLayout(layout: PlayerLayout) {
  view.layout = layout;
  await saveSettings({ player_layout: layout });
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
  const p = d.playing && !d.scratching ? d.positionMs + (now - d.polledAt) * d.speed : d.positionMs;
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
      d.tempo = s.tempo;
      d.speed = s.speed;
      d.beat = s.beat;
    });
    decks.forEach((d, i) => d.keySync && applyKeySync(i));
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
    void loadArt(deck, trackId, d.version);
    d.playing = false;
    d.cueMs = firstMemory?.position_ms ?? snapToBeat(loaded.track.beatgrid, autoCueMs(loaded.detail));
    if (d.keyShift !== 0 && !d.keySync) await setKeyShift(deck, 0);
    // The first loaded deck leads until the user picks another master.
    if (view.master === null) await setMaster(deck);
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

/** Read the deck's album art after loading (doesn't hold up playback). */
async function loadArt(deck: number, trackId: number, version: number) {
  const d = decks[deck];
  if (d.artUrl) URL.revokeObjectURL(d.artUrl);
  d.artUrl = null;
  try {
    const url = await shrink(await trackArtwork(trackId), 360);
    if (d.version === version) d.artUrl = url;
    else if (url) URL.revokeObjectURL(url);
  } catch {
    // No artwork.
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

// ---------------------------------------------------------------------------
// Mixing: tempo, nudge, keylock, key sync, beat sync, master, EQ
// ---------------------------------------------------------------------------

/** Ask the engine for fresh state (e.g. a synced deck's new tempo). */
function refresh() {
  void poll();
}

export async function setTempo(deck: number, tempo: number) {
  const d = decks[deck];
  if (d.sync && view.master !== deck) return; // follows the master
  d.tempo = tempo;
  if (!d.playing) d.speed = tempo;
  await deckSetTempo(deck, tempo);
  refresh();
}

export async function nudge(deck: number, direction: number) {
  const d = decks[deck];
  if (!d.loaded || d.nudging === direction) return;
  d.nudging = direction;
  await deckNudge(deck, direction);
  refresh();
}

export async function setKeylock(deck: number, on: boolean) {
  const d = decks[deck];
  d.keylock = on;
  if (!on && d.keySync) await setKeySync(deck, false);
  await deckSetKeylock(deck, on);
}

export async function setKeyShift(deck: number, semitones: number) {
  decks[deck].keyShift = semitones;
  await deckSetKeyShift(deck, semitones);
}

/** The key a deck sounds in now (with key shift, and the tempo's pitch
 * change if keylock is off). */
export function soundingKey(deck: number): Key | null {
  const d = decks[deck];
  const key = parseKey(d.loaded?.track.musical_key);
  if (!key) return null;
  const tempoShift = d.keylock ? 0 : speedSemitones(d.tempo);
  return shiftKey(key, d.keyShift + tempoShift);
}

/** Key sync: shift this deck's key to fit the master's (keylock on). */
function applyKeySync(deck: number) {
  const d = decks[deck];
  const m = view.master;
  const key = parseKey(d.loaded?.track.musical_key);
  if (m === null || m === deck || !key) return;
  const target = soundingKey(m);
  if (!target) return;
  const shift = keySyncShift(key, target);
  if (shift !== d.keyShift) void setKeyShift(deck, shift);
}

export async function setKeySync(deck: number, on: boolean) {
  const d = decks[deck];
  d.keySync = on;
  if (on) {
    if (!d.keylock) {
      d.keylock = true;
      await deckSetKeylock(deck, true);
    }
    applyKeySync(deck);
  } else {
    await setKeyShift(deck, 0);
  }
}

export async function setSync(deck: number, on: boolean) {
  const d = decks[deck];
  d.sync = on;
  // Syncing with no master: the other loaded deck leads.
  if (on && (view.master === null || view.master === deck)) {
    const other = decks.findIndex((o, i) => i !== deck && o.loaded);
    if (other >= 0) await setMaster(other);
  }
  await deckSetSync(deck, on);
  refresh();
}

export async function setMaster(deck: number | null) {
  view.master = deck;
  await deckSetMaster(deck);
  decks.forEach((d, i) => d.keySync && applyKeySync(i));
  refresh();
}

export async function setEq(deck: number, band: number, knob: number) {
  decks[deck].eq[band] = knob;
  await deckSetEq(deck, band, knob);
}

/** After switching the audio output (Settings), the engine restarts: load
 * every deck's track again where it was (paused) with its tempo, keylock,
 * key, sync, EQ and volume. */
export async function reconnectAudio() {
  const master = view.master;
  for (let i = 0; i < decks.length; i++) {
    const d = decks[i];
    if (!d.loaded) continue;
    const id = d.loaded.track.id;
    const keep = { pos: livePosition(d), cue: d.cueMs, tempo: d.tempo, keylock: d.keylock, keyShift: d.keyShift, sync: d.sync, eq: [...d.eq] };
    d.playing = false;
    await load(i, id);
    d.cueMs = keep.cue;
    await seek(i, keep.pos);
    await deckSetVolume(i, d.volume);
    d.tempo = keep.tempo;
    await deckSetTempo(i, keep.tempo);
    if (keep.keylock) await setKeylock(i, true);
    if (keep.keyShift) await setKeyShift(i, keep.keyShift);
    for (let b = 0; b < keep.eq.length; b++) if (keep.eq[b] !== 0) await setEq(i, b, keep.eq[b]);
    if (keep.sync) await deckSetSync(i, true);
  }
  if (master !== null) await setMaster(master);
  refresh();
}

/** Switch the EQ model (Settings); knobs go back to the centre. */
export async function setMixerModel(id: string) {
  view.mixerModel = id;
  for (let i = 0; i < decks.length; i++) {
    for (let b = 0; b < 4; b++) {
      if (decks[i].eq[b] !== 0) await setEq(i, b, 0);
    }
  }
}
