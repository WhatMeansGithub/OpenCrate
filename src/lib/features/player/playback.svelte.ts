// Player state shared by the deck panel and the track list. The audio
// itself plays in the Rust engine; this mirrors each deck's state, polling
// it while something plays and extrapolating between polls for smooth
// drawing.
import { ask } from "$lib/dialog.svelte";
import { getSettings, setSettings, type EqControls, type PlayerLayout, type Settings, type WaveformStyle } from "$lib/api";
import { markPlayed } from "$lib/ui.svelte";
import { saveToLibrarySoon } from "./libraryEdits";
import { deckLoad, deckPause, deckPlay, deckScratchEnd, deckScratchMove, deckScratchStart, deckSeek, deckSetVolume, deckSetGain, deckSetTempo, deckNudge, deckSetKeylock, deckSetKeyShift, deckSetSync, deckSetSyncMode, deckSetMaster, deckSetEq, decksState, mixerModels, type BeatMarker, type MixerModel, type PlaybackTrack, type Cue, type Loop, type Rgb, audioStatus, trackEditsSave, deckSetGrid, deckSetLoop } from "$lib/features/player/api";
import { onBattery } from "$lib/power.svelte";

import { DETAIL_PER_SECOND, type WaveData } from "./render";
import { saveSettings } from "$lib/settings";
import { loadThumb } from "$lib/artwork.svelte";
import { beatIndexAt, bpmAt, expandGrid, msAtBeatIndex, nearestBeat, setDownbeat, shiftGrid, steadyGrid, toMarkers, type Beat } from "./grid";
import { keySyncShift, parseKey, shiftKey, speedSemitones, type Key } from "./keys";

export { DETAIL_PER_SECOND };

/** Per deck: the heavy drawing data, kept out of reactive state (see
 * render.ts). `DeckView.version` changes whenever this does. */
export const waveData: (WaveData | null)[] = [null, null];

/** Per deck: the latest channel meter reading (1 = full scale), also kept out
 * of reactive state; VuMeter.svelte reads it every frame. */
export const levels = [
  { rms: 0, peak: 0 },
  { rms: 0, peak: 0 },
];

/** The gain knob's range either way, in dB (`GAIN_RANGE_DB` in engine.rs). */
export const GAIN_RANGE_DB = 12;

/** A peak past this is clipping: 0 dB (with room for the number's rounding). */
export const CLIP_LEVEL = 10 ** (0.05 / 20);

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
  /** When the last load finished: engine state asked for before is stale. */
  settledAt: number;
  /** Where Cue returns to (CDJ-style). */
  cueMs: number;
  volume: number;
  /** Gain knob, -1..1 (± GAIN_RANGE_DB). */
  gain: number;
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
  /** Bumped when cues or the grid were edited (views redraw). */
  editRev: number;
  /** Beatgrid editing tools shown. */
  gridEdit: boolean;
  /** The list of cues and loops shown. */
  cueList: boolean;
  /** The deck's loop (ms); `looping` = playing it (else RELOOP can). */
  loop: { start: number; end: number } | null;
  looping: boolean;
  /** LOOP IN pressed: where the loop starts once OUT is pressed. */
  loopInMs: number | null;
  /** Auto loop size in beats. */
  loopBeats: number;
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
    settledAt: 0,
    cueMs: 0,
    volume: 1,
    gain: 0,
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
    editRev: 0,
    gridEdit: false,
    cueList: false,
    loop: null,
    looping: false,
    loopInMs: null,
    loopBeats: 4,
  };
}

export const decks = $state<DeckView[]>([emptyDeck(), emptyDeck()]);

/** Display options shared by all decks (from Settings). */
export const view = $state({
  waveformStyle: "blue" as WaveformStyle,
  /** Waveform frame rate caps (fps; 0 = display rate / same as frameCap). */
  frameCap: 0,
  frameCapBattery: 60,
  layout: "single" as PlayerLayout,
  /** Tempo master (null = none yet). */
  master: null as number | null,
  eqControls: "knobs" as EqControls,
  mixerModel: "djm-900nxs2",
  /** Peak level in dB under each channel strip. */
  meterDb: true,
  models: [] as MixerModel[],
  /** Player collapsed to one line. */
  minimized: false,
  /** Minimize while another screen than the library is open. */
  minimizeElsewhere: false,
  /** Why there may be no sound ("" = fine), shown in the player. */
  audioProblem: "",
  /** Quantize: new cues snap to the beat; hot cue jumps keep the beat. */
  quantize: readQuantize(),
  /** Settings → Player & mixer (Playback): see settings.rs `CHOICES`. */
  trackStart: "cue",
  syncMode: "beat",
  syncButton: "toggle",
  /** Quantize grid in beats (0 = off). */
  quantizeStep: 1,
  timeFormat: "static",
});

/** The quantize setting's value as beats (0 = off). */
export function quantizeSteps(value: string): number {
  return value === "off" ? 0 : value === "1/4" ? 0.25 : value === "1/2" ? 0.5 : Number(value) || 1;
}

/** Take the Playback settings (at start, and when they change). */
export function applyPlaybackSettings(s: Settings) {
  view.trackStart = s.track_start;
  view.syncMode = s.sync_mode;
  view.syncButton = s.sync_button;
  view.quantizeStep = quantizeSteps(s.quantize);
  view.timeFormat = s.time_format;
  for (const d of decks) d.zoom = s.waveform_zoom / 2;
}

function readQuantize(): boolean {
  try {
    return localStorage.getItem("krate-quantize") !== "0";
  } catch {
    return true;
  }
}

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
    view.waveformStyle = s.waveform_style;
    view.mixerModel = s.mixer_model;
    view.meterDb = s.meter_db;
    view.frameCap = s.frame_cap;
    view.frameCapBattery = s.frame_cap_battery;
    applyPlaybackSettings(s);
  } catch {
    // Defaults stay.
  }
}

export { saveSettings };

// Frame rate: the waveforms draw on every display refresh (up to 120 Hz on
// ProMotion screens) unless capped in Settings, with a separate cap on
// battery.

/** The cap that applies right now (fps; 0 = none). */
export function frameCap(): number {
  return onBattery() && view.frameCapBattery > 0 ? view.frameCapBattery : view.frameCap;
}

/** One per draw loop: says whether a frame is due under the cap. */
export class FrameGate {
  private last = 0;
  due(now: number): boolean {
    const cap = frameCap();
    // 2 ms slack, so a 60 fps cap on a 120 Hz screen draws every 2nd frame.
    if (cap > 0 && now - this.last < 1000 / cap - 2) return false;
    this.last = now;
    return true;
  }
}

/** Measured rates, for the meter (Settings → Player & mixer): display
 * refreshes and waveform frames drawn per second. */
export const fps = $state({ display: 0, drawn: 0, show: readShowFps() });
function readShowFps(): boolean {
  try {
    return localStorage.getItem("krate-show-fps") === "1";
  } catch {
    return false;
  }
}
export function setShowFps(on: boolean) {
  fps.show = on;
  try {
    localStorage.setItem("krate-show-fps", on ? "1" : "0");
  } catch {
    // Not remembered; fine.
  }
}
let ticks = 0;
let drawn = 0;
let meterFrom = 0;
let lastLog = 0;
/** The display refresh being counted, and whether a waveform drew in it. */
let frameAt = -1;
let frameDrawn = false;
/** Called by every deck's waveform on every display refresh (`didDraw`:
 * it was redrawn). Both decks share one refresh (same `now`), so it's
 * counted once, and as drawn if either deck drew. */
export function countFrame(now: number, didDraw: boolean) {
  if (now !== frameAt) {
    frameAt = now;
    frameDrawn = false;
    ticks += 1;
  }
  if (didDraw && !frameDrawn) {
    frameDrawn = true;
    drawn += 1;
  }
  if (!meterFrom) meterFrom = now;
  const span = now - meterFrom;
  if (span < 1000) return;
  fps.display = Math.round((ticks * 1000) / span);
  fps.drawn = Math.round((drawn * 1000) / span);
  ticks = 0;
  drawn = 0;
  meterFrom = now;
  // Development builds: write the rates to the dev log while playing.
  if (import.meta.env.DEV && decks.some((d) => d.playing) && now - lastLog > 5000) {
    lastLog = now;
    console.warn(`[fps] display ${fps.display}/s, waveform drawn ${fps.drawn}/s, cap ${frameCap() || "none"}, battery ${onBattery()}`);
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
  let p = d.playing && !d.scratching ? d.positionMs + (now - d.polledAt) * d.speed : d.positionMs;
  // Inside a loop the engine jumps back at its end; so does the picture.
  if (d.looping && d.loop && p >= d.loop.end && d.positionMs < d.loop.end) {
    p = d.loop.start + ((p - d.loop.start) % (d.loop.end - d.loop.start));
  }
  return Math.min(p, d.loaded.duration_ms);
}

let polling: ReturnType<typeof setInterval> | undefined;
let polls = 0;

/** While something plays, check the audio output really runs; explain if
 * it doesn't (instead of a silent, frozen player). */
export async function checkAudio() {
  try {
    const s = await audioStatus();
    if (!s || s.running || s.uptime_ms < 1500) {
      view.audioProblem = "";
      return;
    }
    view.audioProblem = s.error
      ? `The audio output reported a problem: ${s.error}. Try another device in Settings → Audio.`
      : s.never_ran
        ? "The audio output hasn't started, so there's no sound. Check the Mac's sound output, or pick a device in Settings → Audio."
        : "The audio output stopped. Check the connected device, or pick another in Settings → Audio.";
  } catch {
    // Not important enough to report.
  }
}

async function poll() {
  try {
    const asked = performance.now();
    const states = await decksState();
    const now = performance.now();
    states.forEach((s, i) => {
      const d = decks[i];
      // Before the checks below: a scratched deck is audible too.
      if (levels[i]) levels[i] = { rms: s.rms, peak: s.peak };
      // A reply to a question asked before the deck finished loading still
      // has the old position (the jump to the cue hadn't reached the audio
      // thread): it would put the playhead back at 0.
      if (!d || d.scratching || d.loading || d.settledAt > asked) return;
      d.playing = s.playing;
      d.positionMs = s.position_ms;
      d.polledAt = now;
      // Never 0: that would stop the waveform and BPM display dead.
      d.tempo = s.tempo > 0 ? s.tempo : 1;
      d.speed = s.speed > 0 ? s.speed : d.tempo;
      d.beat = s.beat;
    });
    decks.forEach((d, i) => d.keySync && applyKeySync(i));
    if (++polls % 20 === 0) void checkAudio();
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
  for (const l of levels) l.rms = l.peak = 0;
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
    // Loading into the master deck: like a CDJ, the master role first
    // passes to the other deck if it's synced or playing, so that deck
    // keeps its tempo instead of following the new track.
    if (view.master === deck) {
      const other = decks.findIndex((o, i) => i !== deck && o.loaded && (o.sync || o.playing));
      if (other >= 0) await setMaster(other);
    }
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
    beatsOf[deck] = expandGrid(loaded.track.beatgrid, loaded.duration_ms);
    if (loaded.track.edited.beatgrid) loaded.track.bpm = gridBpm(deck, 0) ?? loaded.track.bpm;
    d.loaded = { track: loaded.track, duration_ms: loaded.duration_ms };
    // Repair edits saved with stacked duplicate memory cues (older OpenCrate).
    if (loaded.track.edited.cues && uniqueCues(loaded.track.cues).length < loaded.track.cues.length) {
      commit(deck, { cues: loaded.track.cues });
    }
    d.version += 1;
    d.gridEdit = false;
    // The engine forgets the loop with the old track.
    d.loop = null;
    d.looping = false;
    d.loopInMs = null;
    void loadArt(deck, trackId, d.version);
    d.playing = false;
    // (Never before the audio starts: a stored position can sit just ahead of it.)
    d.cueMs = Math.max(0, firstMemory?.position_ms ?? snapToBeat(loaded.track.beatgrid, autoCueMs(loaded.detail)));
    // "Track start" setting: park at 0:00 instead (CUE still returns there).
    if (view.trackStart === "start") d.cueMs = 0;
    if (d.keyShift !== 0 && !d.keySync) await setKeyShift(deck, 0);
    // The first loaded deck leads until the user picks another master.
    if (view.master === null) await setMaster(deck);
    d.positionMs = d.cueMs;
    d.polledAt = performance.now();
    await deckSeek(deck, d.cueMs);
    await deckSetVolume(deck, d.volume);
    await deckSetGain(deck, d.gain * GAIN_RANGE_DB);
    // Let the audio thread take the jump, then ask where it really is.
    await new Promise((r) => setTimeout(r, 80));
    d.loading = false;
    d.settledAt = performance.now();
    refresh();
  } catch (e) {
    d.error = String(e);
  } finally {
    d.loading = false;
    d.settledAt = performance.now();
  }
}

/** Read the deck's album art after loading (doesn't hold up playback). */
async function loadArt(deck: number, trackId: number, version: number) {
  const d = decks[deck];
  if (d.artUrl) URL.revokeObjectURL(d.artUrl);
  d.artUrl = null;
  try {
    const url = await loadThumb(trackId, 360);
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
  markPlayed(d.loaded.track.location);
  d.polledAt = performance.now();
  startPolling();
  setTimeout(() => void checkAudio(), 1600);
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
  // Jumping out of a playing loop leaves it (RELOOP brings it back).
  if (d.looping && d.loop && (clamped < d.loop.start - 1 || clamped >= d.loop.end)) {
    d.looping = false;
    await deckSetLoop(deck, null);
  }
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

/** Hot cue: jump there and play (as on a CDJ). With quantize on and the
 * deck playing, the jump keeps the beat: it lands as far past the cue as
 * the deck was past its last beat. */
export async function hotCue(deck: number, ms: number) {
  const d = decks[deck];
  const beats = beatsOf[deck];
  if (view.quantize && view.quantizeStep > 0 && d.playing && beats.length > 1) {
    const pos = livePosition(d);
    const k = nearestBeat(beats, pos);
    ms += pos - beats[k].t;
  }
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

export async function setGain(deck: number, knob: number) {
  decks[deck].gain = knob;
  await deckSetGain(deck, knob * GAIN_RANGE_DB);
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

/** The SYNC button: with "Shift disables sync" (Settings), Shift+click
 * switches sync off and a plain click only switches it on. */
export async function syncButton(deck: number, shift: boolean) {
  const d = decks[deck];
  if (view.syncButton === "shift") return setSync(deck, shift ? false : true);
  return setSync(deck, !d.sync);
}

/** The sync mode setting changed: tell the engine (if it runs). */
export async function applySyncMode(mode: string) {
  view.syncMode = mode;
  if (decks.some((d) => d.loaded)) await deckSetSyncMode(mode).catch(() => {});
}

export async function setSync(deck: number, on: boolean) {
  const d = decks[deck];
  d.sync = on;
  // Syncing with no master: the other loaded deck leads.
  if (on && (view.master === null || view.master === deck)) {
    const other = decks.findIndex((o, i) => i !== deck && o.loaded);
    if (other >= 0) await setMaster(other);
  }
  await deckSetSync(deck, on, view.syncMode);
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
    const keep = { pos: livePosition(d), cue: d.cueMs, tempo: d.tempo, keylock: d.keylock, keyShift: d.keyShift, sync: d.sync, eq: [...d.eq], loop: d.loop, looping: d.looping };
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
    if (keep.sync) await deckSetSync(i, true, view.syncMode);
    d.loop = keep.loop;
    d.looping = keep.looping;
    await applyLoop(i);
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

// ---------------------------------------------------------------------------
// Editing cues and beatgrids (saved in OpenCrate only)
// ---------------------------------------------------------------------------

/** Every beat of each deck's grid (kept out of reactive state). */
const beatsOf: Beat[][] = [[], []];

/** Hot cue colours, A-H: each exactly one of Rekordbox's cue colours, so
 * they're saved to Rekordbox unchanged (see `PLAYER_CUE_COLORS` in the
 * Rekordbox reader). */
export const CUE_COLORS: { name: string; color: Rgb }[] = [
  { name: "Green", color: { r: 40, g: 226, b: 20 } },
  { name: "Red", color: { r: 255, g: 0, b: 0 } },
  { name: "Orange", color: { r: 255, g: 140, b: 0 } },
  { name: "Yellow", color: { r: 255, g: 232, b: 0 } },
  { name: "Aqua", color: { r: 0, g: 224, b: 255 } },
  { name: "Blue", color: { r: 0, g: 112, b: 255 } },
  { name: "Purple", color: { r: 179, g: 0, b: 255 } },
  { name: "Pink", color: { r: 255, g: 0, b: 161 } },
];

export function setQuantize(on: boolean) {
  view.quantize = on;
  try {
    localStorage.setItem("krate-quantize", on ? "1" : "0");
  } catch {
    // Session only.
  }
}

/** `ms` snapped to the nearest beat when quantize is on. */
function snap(deck: number, ms: number): number {
  const beats = beatsOf[deck];
  const step = view.quantizeStep;
  if (!view.quantize || step === 0 || beats.length === 0) return ms;
  const k = nearestBeat(beats, ms);
  if (step === 1) return beats[k].t;
  if (step < 1) {
    // Fractions of a beat: between the beats of the grid.
    const b = beatIndexAt(beats, ms);
    return b === null ? beats[k].t : msAtBeatIndex(beats, Math.round(b / step) * step);
  }
  // Whole bars (4 beats): the nearest downbeat.
  const back = beats[k].n - 1;
  const lo = Math.max(0, k - back);
  const hi = Math.min(beats.length - 1, k - back + step);
  return Math.abs(beats[lo].t - ms) <= Math.abs(beats[hi].t - ms) ? beats[lo].t : beats[hi].t;
}

const saveTimers: (ReturnType<typeof setTimeout> | undefined)[] = [undefined, undefined];

/** Apply edited cues, loops and/or grid to a deck, redraw, and save them
 * to OpenCrate's database shortly after. */
function commit(deck: number, change: { cues?: Cue[]; loops?: Loop[]; beats?: Beat[] }) {
  const d = decks[deck];
  const data = waveData[deck];
  if (!d.loaded || !data) return;
  const track = d.loaded.track;
  if (change.cues) {
    track.cues = uniqueCues([...change.cues].sort((a, b) => a.position_ms - b.position_ms));
    track.edited.cues = true;
    data.cues = track.cues;
  }
  if (change.loops) {
    track.loops = [...change.loops].sort((a, b) => a.start_ms - b.start_ms);
    track.edited.loops = true;
    data.loops = track.loops;
  }
  if (change.beats) {
    beatsOf[deck] = change.beats;
    track.beatgrid = toMarkers(change.beats);
    track.edited.beatgrid = true;
    data.beatgrid = track.beatgrid;
    track.bpm = gridBpm(deck, livePosition(d)) ?? track.bpm;
    void deckSetGrid(deck, track.beatgrid, d.loaded.duration_ms);
  }
  d.editRev += 1;
  clearTimeout(saveTimers[deck]);
  const trackId = track.id;
  pendingSave[deck] = async () => {
    await trackEditsSave(trackId, {
      cues: track.edited.cues ? track.cues : null,
      loops: track.edited.loops ? track.loops : null,
      beatgrid: track.edited.beatgrid ? track.beatgrid : null,
    });
    saveToLibrarySoon(trackId);
  };
  saveTimers[deck] = setTimeout(() => void flushEdits(deck), 300);
}

/** Cues and loops of a song were changed elsewhere (a player on the network):
 * a deck with the song loaded shows them, and drops its own unsaved edit. */
export function setCuesFromOutside(trackId: number, cues: Cue[], loops: Loop[], beatgrid: BeatMarker[]) {
  decks.forEach((d, deck) => {
    const data = waveData[deck];
    if (!d.loaded || !data || d.loaded.track.id !== trackId) return;
    clearTimeout(saveTimers[deck]);
    pendingSave[deck] = null;
    const track = d.loaded.track;
    track.cues = uniqueCues([...cues].sort((a, b) => a.position_ms - b.position_ms));
    track.loops = [...loops].sort((a, b) => a.start_ms - b.start_ms);
    track.edited.cues = true;
    track.edited.loops = true;
    data.cues = track.cues;
    data.loops = track.loops;
    // A grid edited on the player.
    if (JSON.stringify(beatgrid) !== JSON.stringify(track.beatgrid)) {
      track.beatgrid = beatgrid;
      track.edited.beatgrid = true;
      data.beatgrid = beatgrid;
      beatsOf[deck] = expandGrid(beatgrid, d.loaded.duration_ms);
      track.bpm = gridBpm(deck, livePosition(d)) ?? track.bpm;
      void deckSetGrid(deck, beatgrid, d.loaded.duration_ms);
    }
    d.editRev += 1;
  });
}

const pendingSave: ((() => Promise<void>) | null)[] = [null, null];

/** Save a deck's edits now if a save is still waiting (e.g. before
 * writing them to a DJ app). */
export async function flushEdits(deck: number) {
  clearTimeout(saveTimers[deck]);
  const save = pendingSave[deck];
  pendingSave[deck] = null;
  if (save) await save();
}

/** The grid's tempo near `ms`, rounded to 0.01 BPM. */
function gridBpm(deck: number, ms: number): number | null {
  const bpm = bpmAt(beatsOf[deck], ms);
  return bpm === null ? null : Math.round(bpm * 100) / 100;
}

/** Set hot cue `slot` (0-7) where the deck is now. */
export function setHotCue(deck: number, slot: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  const cues = d.loaded.track.cues.filter((c) => c.slot !== slot);
  // Named like a player names them ("Cue 1" on pad 1).
  cues.push({ slot, position_ms: snap(deck, livePosition(d)), name: `Cue ${slot + 1}`, color: CUE_COLORS[slot % 8].color });
  commit(deck, { cues });
}

export function deleteCue(deck: number, cue: Cue) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { cues: d.loaded.track.cues.filter((c) => c !== cue) });
}

export function setCueColor(deck: number, cue: Cue, color: Rgb) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { cues: d.loaded.track.cues.map((c) => (c === cue ? { ...c, color } : c)) });
}

export function renameCue(deck: number, cue: Cue, name: string) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { cues: d.loaded.track.cues.map((c) => (c === cue ? { ...c, name } : c)) });
}

const memories = (d: DeckView) => (d.loaded?.track.cues ?? []).filter((c) => c.slot === null);

/** The memory cue the deck is parked on (within 30 ms), if any. */
export function memoryHere(deck: number): Cue | null {
  const d = decks[deck];
  const pos = livePosition(d);
  return memories(d).find((c) => Math.abs(Math.max(0, c.position_ms) - pos) < 30) ?? null;
}

/** MEMORY: store a memory cue where the playhead is (snapped with
 * quantize), or delete the one the deck is parked on. Paused, the new cue
 * also becomes the cue point. Never stores a second cue on the same spot. */
export async function toggleMemoryCue(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  const here = memoryHere(deck);
  if (here) return deleteCue(deck, here);
  const pos = snap(deck, livePosition(d));
  const existing = memories(d).find((c) => Math.abs(Math.max(0, c.position_ms) - pos) < 30);
  if (!existing) {
    commit(deck, { cues: [...d.loaded.track.cues, { slot: null, position_ms: pos, name: "", color: null }] });
  }
  if (!d.playing) {
    d.cueMs = Math.max(0, existing?.position_ms ?? pos);
    await seek(deck, d.cueMs);
  }
}

/** Memory cues on the same spot (within 1 ms) only once; hot cues as they are. */
function uniqueCues(cues: Cue[]): Cue[] {
  const seen: number[] = [];
  return cues.filter((c) => {
    if (c.slot !== null) return true;
    if (seen.some((p) => Math.abs(p - c.position_ms) < 1)) return false;
    seen.push(c.position_ms);
    return true;
  });
}

/** CALL: jump to the previous / next memory cue and make it the cue point. */
export async function callMemory(deck: number, direction: -1 | 1) {
  const d = decks[deck];
  const pos = livePosition(d);
  const list = memories(d).map((c) => Math.max(0, c.position_ms));
  const target = direction > 0 ? list.find((t) => t > pos + 30) : list.reverse().find((t) => t < pos - 30);
  if (target === undefined) return;
  d.cueMs = target;
  if (d.playing) await pause(deck);
  await seek(deck, target);
}

// Beatgrid tools

function beatsForEdit(deck: number): Beat[] | null {
  const d = decks[deck];
  if (!d.loaded) return null;
  if (beatsOf[deck].length > 1) return beatsOf[deck];
  // No grid yet: start one from the track's BPM, or 120.
  return steadyGrid([], livePosition(d), d.loaded.track.bpm || 120, d.loaded.duration_ms);
}

/** Move the grid earlier (negative) or later by `ms`. */
export function gridShift(deck: number, ms: number) {
  const beats = beatsForEdit(deck);
  if (beats) commit(deck, { beats: shiftGrid(beats, ms) });
}

/** Make the playhead a downbeat (beat 1 of a bar). */
export function gridDownbeatHere(deck: number) {
  const beats = beatsForEdit(deck);
  if (beats) commit(deck, { beats: setDownbeat(beats, livePosition(decks[deck])) });
}

/** Set a steady tempo, keeping the beat nearest the playhead in place. */
export function gridSetBpm(deck: number, bpm: number) {
  const d = decks[deck];
  const beats = beatsForEdit(deck);
  if (!beats || !d.loaded || !(bpm >= 40 && bpm <= 300)) return;
  commit(deck, { beats: steadyGrid(beats, livePosition(d), bpm, d.loaded.duration_ms) });
}

/** The tempo the grid has at the playhead. */
export function gridBpmHere(deck: number): number | null {
  return gridBpm(deck, livePosition(decks[deck]));
}

/** Go back to the DJ library's own cues, loops or grid (forgets OpenCrate's
 * edits of that part). */
export async function revertEdits(deck: number, part: "cues" | "loops" | "beatgrid") {
  const d = decks[deck];
  if (!d.loaded) return;
  const track = d.loaded.track;
  clearTimeout(saveTimers[deck]);
  pendingSave[deck] = null;
  await trackEditsSave(track.id, {
    cues: part === "cues" || !track.edited.cues ? null : track.cues,
    loops: part === "loops" || !track.edited.loops ? null : track.loops,
    beatgrid: part === "beatgrid" || !track.edited.beatgrid ? null : track.beatgrid,
  });
  // Reload with the library's data, where the deck was.
  const pos = livePosition(d);
  const cue = d.cueMs;
  if (d.playing) await pause(deck);
  await load(deck, track.id);
  d.cueMs = cue;
  await seek(deck, pos);
}

// ---------------------------------------------------------------------------
// Loops: LOOP IN / OUT, RELOOP / EXIT, auto beat loops, halve / double, and
// the track's saved loops (call, save, rename, recolour, delete)
// ---------------------------------------------------------------------------

/** Auto loop sizes in beats. */
export const LOOP_SIZES = [0.25, 0.5, 1, 2, 4, 8, 16, 32];

/** "1/4", "1/2", "1", "32"… */
export function beatsLabel(beats: number): string {
  return beats < 1 ? `1/${Math.round(1 / beats)}` : String(beats);
}

/** Tell the engine about the deck's loop. */
async function applyLoop(deck: number) {
  const d = decks[deck];
  await deckSetLoop(deck, d.looping && d.loop ? [d.loop.start, d.loop.end] : null);
}

/** The position `beats` beats after `startMs` (on the grid; without one,
 * at the track's tempo or 120 BPM). */
function beatsAfter(deck: number, startMs: number, beats: number): number {
  const b = beatIndexAt(beatsOf[deck], startMs);
  if (b !== null) return msAtBeatIndex(beatsOf[deck], b + beats);
  const bpm = decks[deck].loaded?.track.bpm || 120;
  return startMs + (beats * 60000) / bpm;
}

/** The loop's length in beats (to the nearest 1/32), if there's a grid. */
export function loopBeatsOf(deck: number, loop: { start: number; end: number }): number | null {
  const a = beatIndexAt(beatsOf[deck], loop.start);
  const b = beatIndexAt(beatsOf[deck], loop.end);
  if (a === null || b === null) return null;
  return Math.round((b - a) * 32) / 32;
}

async function startLoop(deck: number, start: number, end: number) {
  const d = decks[deck];
  if (!d.loaded || end - start < 5) return;
  d.loop = { start, end: Math.min(end, d.loaded.duration_ms) };
  d.looping = true;
  d.loopInMs = null;
  await applyLoop(deck);
}

/** LOOP IN: the loop will start here (snapped with quantize). */
export async function loopIn(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  if (d.looping) {
    d.looping = false;
    await applyLoop(deck);
  }
  d.loopInMs = snap(deck, livePosition(d));
}

/** LOOP OUT: loop from LOOP IN to here. While looping (no new IN), moves
 * the loop's end here. */
export async function loopOut(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  const start = d.loopInMs ?? (d.looping ? d.loop?.start : undefined);
  if (start === undefined) return;
  const end = snap(deck, livePosition(d));
  if (end > start + 5) await startLoop(deck, start, end);
}

/** RELOOP / EXIT: leave the loop, or go back to its start and loop again. */
export async function reloopExit(deck: number) {
  const d = decks[deck];
  if (!d.loaded || !d.loop) return;
  if (d.looping) {
    d.looping = false;
    await applyLoop(deck);
    return;
  }
  const { start, end } = d.loop;
  await seek(deck, start);
  await startLoop(deck, start, end);
}

/** Auto loop of `beats` beats from here (from the nearest beat with
 * quantize). Pressed again with the same size, leaves the loop. */
export async function autoLoop(deck: number, beats: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  d.loopBeats = beats;
  if (d.looping && d.loop && loopBeatsOf(deck, d.loop) === beats) {
    d.looping = false;
    await applyLoop(deck);
    return;
  }
  const pos = livePosition(d);
  let start = snap(deck, pos);
  // Never start ahead of the playhead (it would play into the loop late).
  if (start > pos + 1 && view.quantize && view.quantizeStep > 0) {
    const b = beatIndexAt(beatsOf[deck], pos);
    if (b !== null) start = msAtBeatIndex(beatsOf[deck], Math.floor(b));
  }
  await startLoop(deck, start, beatsAfter(deck, start, beats));
}

/** Halve (0.5) or double (2) the loop, keeping its start; without a loop,
 * changes the auto loop size. */
export async function resizeLoop(deck: number, factor: 0.5 | 2) {
  const d = decks[deck];
  const i = LOOP_SIZES.indexOf(d.loopBeats);
  d.loopBeats = LOOP_SIZES[Math.max(0, Math.min(LOOP_SIZES.length - 1, (i < 0 ? 4 : i) + (factor > 1 ? 1 : -1)))];
  if (!d.loaded || !d.loop) return;
  const { start, end } = d.loop;
  const beats = loopBeatsOf(deck, d.loop);
  const newEnd = beats !== null ? beatsAfter(deck, start, beats * factor) : start + (end - start) * factor;
  if (newEnd - start < 5) return;
  d.loop = { start, end: Math.min(newEnd, d.loaded.duration_ms) };
  if (d.looping) await applyLoop(deck);
}

/** Call a saved loop: jump to its start and loop it. */
export async function callLoop(deck: number, l: Loop) {
  const d = decks[deck];
  if (!d.loaded) return;
  if (!d.playing) d.cueMs = Math.max(0, l.start_ms);
  await seek(deck, l.start_ms);
  await startLoop(deck, l.start_ms, l.end_ms);
}

/** Jump to a cue from the cue list: stopped, it becomes the cue point. */
export async function callCue(deck: number, c: Cue) {
  const d = decks[deck];
  if (!d.loaded) return;
  if (!d.playing) d.cueMs = Math.max(0, c.position_ms);
  await seek(deck, c.position_ms);
}

/** Save the deck's loop with the track (once per spot). */
export function saveLoop(deck: number) {
  const d = decks[deck];
  if (!d.loaded || !d.loop) return;
  const { start, end } = d.loop;
  const loops = d.loaded.track.loops;
  if (loops.some((l) => Math.abs(l.start_ms - start) < 1 && Math.abs(l.end_ms - end) < 1)) return;
  // Like a player: a loop on a pad, named "Loop 3" for pad 3... Players only
  // get loops on a pad. Rekordbox shares its 8 pads between hot cues and hot
  // loops, so the pad is one no hot cue uses. With none free it stays a
  // memory loop.
  const cues = d.loaded.track.cues;
  const free = [0, 1, 2, 3, 4, 5, 6, 7].find((n) => !loops.some((l) => l.slot === n) && !cues.some((c) => c.slot === n));
  const pad = free ?? null;
  commit(deck, {
    loops: [...loops, { slot: pad, start_ms: start, end_ms: end, name: pad === null ? "" : `Loop ${pad + 1}`, color: pad === null ? null : CUE_COLORS[pad % 8].color }],
  });
}

/** Is the deck's loop saved with the track already? */
export function loopSaved(deck: number): boolean {
  const d = decks[deck];
  const lp = d.loop;
  return !!lp && (d.loaded?.track.loops ?? []).some((l) => Math.abs(l.start_ms - lp.start) < 1 && Math.abs(l.end_ms - lp.end) < 1);
}

export function deleteLoop(deck: number, loop: Loop) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { loops: d.loaded.track.loops.filter((l) => l !== loop) });
}

export function renameLoop(deck: number, loop: Loop, name: string) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { loops: d.loaded.track.loops.map((l) => (l === loop ? { ...l, name } : l)) });
}

export function setLoopColor(deck: number, loop: Loop, color: Rgb) {
  const d = decks[deck];
  if (!d.loaded) return;
  commit(deck, { loops: d.loaded.track.loops.map((l) => (l === loop ? { ...l, color } : l)) });
}
