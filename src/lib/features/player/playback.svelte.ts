// Player state shared by the deck panel and the track list. The decks live in
// Rust (krate_core::deck holds the rules, the audio engine plays): this
// mirrors them from `deck-changed` events, sends what the user does back as
// actions, and extrapolates between events for smooth drawing.
import { listen } from "@tauri-apps/api/event";
import { ask } from "$lib/dialog.svelte";
import { getSettings, setSettings, type EqControls, type PlayerLayout, type Settings, type WaveformStyle } from "$lib/api";
import { markPlayed } from "$lib/ui.svelte";
import { deckAction, deckActionWait, deckSnapshot, mixerModels, type MixerModel, type PlaybackTrack, type Cue, type Loop, type Rgb, type EditPart, type DeckSnapshot, type DeckStatus, audioStatus } from "$lib/features/player/api";
import { onBattery } from "$lib/power.svelte";

import { DETAIL_PER_SECOND, type WaveData } from "./render";
import { saveSettings } from "$lib/settings";
import { loadThumb } from "$lib/artwork.svelte";
import { beatIndexAt, bpmAt, expandGrid, type Beat } from "./grid";
import { parseKey, shiftKey, speedSemitones, type Key } from "./keys";

export { DETAIL_PER_SECOND };

/** Decks A-D. The layout says how many are shown. */
export const DECKS = 4;
export const letter = (deck: number) => String.fromCharCode(65 + deck);
const perDeck = <T>(make: () => T): T[] => Array.from({ length: DECKS }, make);

/** Per deck: the heavy drawing data, kept out of reactive state (see
 * render.ts). `DeckView.version` changes whenever this does. */
export const waveData: (WaveData | null)[] = perDeck(() => null);

/** Per deck: the latest channel meter reading (1 = full scale), also kept out
 * of reactive state; VuMeter.svelte reads it every frame. */
export const levels = perDeck(() => ({ rms: 0, peak: 0 }));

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
  /** Last position reported by Rust, and when (performance.now()). */
  positionMs: number;
  polledAt: number;
  /** Where Cue returns to (CDJ-style). */
  cueMs: number;
  volume: number;
  /** Gain knob, -1..1 (± GAIN_RANGE_DB). */
  gain: number;
  /** CUE held at the cue point: playing until released. */
  previewing: boolean;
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
  /** Cued in the headphones. */
  pfl: boolean;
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
    gain: 0,
    previewing: false,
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
    pfl: false,
  };
}

export const decks = $state<DeckView[]>(perDeck(emptyDeck));

/** Display options shared by all decks (from Settings). */
export const view = $state({
  waveformStyle: "blue" as WaveformStyle,
  /** Waveform frame rate caps (fps; 0 = display rate / same as frameCap). */
  frameCap: 0,
  frameCapBattery: 60,
  layout: "single" as PlayerLayout,
  /** Tempo master (null = none yet). */
  master: null as number | null,
  /** -1 (decks A and C) .. 1 (decks B and D). */
  crossfader: 0,
  /** Headphones: 0 = cued decks .. 1 = the mix, and their volume. */
  cueMix: 0,
  headphoneVolume: 1,
  /** The audio output has headphones / sends each deck to a hardware mixer
   * (see `refreshOutput`). */
  headphones: false,
  externalMixer: false,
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
  /** Settings → Player & mixer: how the SYNC button works. */
  syncButton: "toggle",
  timeFormat: "static",
  /** Bars in a phrase (the phrase tracker). */
  phraseBars: 16,
});

/** Take the Playback settings shown here (at start, and when they change;
 * Rust takes its own when they're saved). */
export function applyPlaybackSettings(s: Settings) {
  view.syncButton = s.sync_button;
  view.timeFormat = s.time_format;
  view.phraseBars = Number(s.phrase_bars) || 16;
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

// ---------------------------------------------------------------------------
// Mirroring the decks
// ---------------------------------------------------------------------------

/** The beats of a deck's grid (empty without one). Not reactive. */
export const gridOf = (deck: number) => beatsOf[deck];

/** Phase against the tempo master: where this deck's beat falls within the
 * master's (-0.5..0.5); null without a master or grids. */
export function phaseOf(deck: number): number | null {
  const m = view.master;
  if (m === null || m === deck) return null;
  const d = decks[deck];
  const o = decks[m];
  const mine = d.loaded?.track.bpm;
  const theirs = o.loaded?.track.bpm;
  if (d.beat === null || o.beat === null || !mine || !theirs) return null;
  const ratio = (mine * d.tempo) / (theirs * o.tempo);
  const k = [0.5, 1, 2].reduce((a, b) => (Math.abs(Math.log(b / ratio)) < Math.abs(Math.log(a / ratio)) ? b : a));
  const x = d.beat - o.beat * k;
  return x - Math.round(x);
}

/** The newest snapshot taken (events and replies can cross). */
let lastSeq = 0;
/** Per deck: which `data_rev` is shown, and the beats of its grid. */
const dataRev = perDeck(() => 0);
const beatsOf: Beat[][] = perDeck(() => []);
let meterReads = 0;

function adopt(s: DeckSnapshot) {
  const fresh = s.seq > lastSeq;
  if (fresh) lastSeq = s.seq;
  s.decks.forEach((n, i) => {
    const d = decks[i];
    if (!d) return;
    // The track and waveform come only once, so even from a late snapshot.
    adoptTrack(i, n);
    if (fresh) adoptState(i, n);
  });
  if (!fresh) return;
  view.master = s.master;
  view.crossfader = s.crossfader;
  view.cueMix = s.cue_mix;
  view.headphoneVolume = s.headphone_volume;
  if (view.quantize !== s.quantize) rememberQuantize(s.quantize);
  s.levels?.forEach((l, i) => {
    if (levels[i]) levels[i] = l;
  });
  if (s.levels && ++meterReads % 20 === 0) void checkAudio();
  if (!decks.some((d) => d.playing || d.scratching)) for (const l of levels) l.rms = l.peak = 0;
}

function adoptTrack(deck: number, n: DeckStatus) {
  const d = decks[deck];
  if (!n.track || n.data_rev <= dataRev[deck]) return;
  const { track, duration_ms } = n.track;
  const loaded = n.wave && n.version > d.version ? n.wave : null;
  const data = loaded
    ? {
        durationMs: duration_ms,
        detail: Uint8Array.from(loaded.detail),
        bands: [Uint8Array.from(loaded.bands[0]), Uint8Array.from(loaded.bands[1]), Uint8Array.from(loaded.bands[2])] as WaveData["bands"],
        cues: track.cues,
        loops: track.loops,
        beatgrid: track.beatgrid,
      }
    : waveData[deck];
  // An edit before the waveform arrived: the full snapshot brings both.
  if (!data) return;
  dataRev[deck] = n.data_rev;
  data.cues = track.cues;
  data.loops = track.loops;
  data.beatgrid = track.beatgrid;
  waveData[deck] = data;
  beatsOf[deck] = expandGrid(track.beatgrid, duration_ms);
  d.loaded = { track, duration_ms };
  d.editRev = n.edit_rev;
  if (loaded) {
    d.version = n.version;
    d.gridEdit = false;
    void loadArt(deck, track.id, d.version);
    // The engine runs now, so it knows what the output can do.
    void refreshOutput();
  }
}

function adoptState(deck: number, n: DeckStatus) {
  const d = decks[deck];
  if (n.playing && !d.playing && d.loaded) {
    markPlayed(d.loaded.track.location);
    setTimeout(() => void checkAudio(), 1600);
  }
  d.loading = n.loading;
  d.error = n.error;
  d.playing = n.playing;
  // While the hand is on the waveform, it knows best where it is.
  if (!(d.scratching && n.scratching)) d.positionMs = n.position_ms;
  d.polledAt = performance.now();
  d.scratching = n.scratching;
  d.cueMs = n.cue_ms;
  d.volume = n.volume;
  d.gain = n.gain;
  d.previewing = n.previewing;
  d.tempo = n.tempo;
  d.tempoRange = n.tempo_range;
  d.speed = n.speed;
  d.nudging = n.nudging;
  d.keylock = n.keylock;
  d.keyShift = n.key_shift;
  d.keySync = n.key_sync;
  d.sync = n.sync;
  d.beat = n.beat;
  // Element by element, and the loop only when it moved: a new array or
  // object would redraw everything showing it, 20 times a second.
  n.eq.forEach((knob, band) => (d.eq[band] = knob));
  if (d.loop?.start !== n.loop?.start || d.loop?.end !== n.loop?.end) d.loop = n.loop;
  d.looping = n.looping;
  d.loopInMs = n.loop_in_ms;
  d.loopBeats = n.loop_beats;
  d.pfl = n.pfl;
}

let connected: Promise<void> | null = null;

/** Listen for changes and take the decks as they are (once). */
function connectDecks() {
  connected ??= (async () => {
    await listen<DeckSnapshot>("deck-changed", (e) => adopt(e.payload));
    // Quantize is remembered here, in the window.
    await deckAction({ type: "set_quantize", on: view.quantize });
    adopt(await deckSnapshot());
  })().catch((e) => console.warn("decks:", e));
  return connected;
}

/** Load the mixer settings and models (once, when the player appears). */
export async function initMixer() {
  void connectDecks();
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
  await refreshOutput();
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
 * it was redrawn). All decks share one refresh (same `now`), so it's
 * counted once, and as drawn if any deck drew. */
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

/** How many decks a layout shows. */
export function deckCount(layout: PlayerLayout = view.layout): number {
  return layout === "quad" ? 4 : layout === "double" ? 2 : 1;
}

/** Switch the player layout and remember it. */
export async function setLayout(layout: PlayerLayout) {
  view.layout = layout;
  await saveSettings({ player_layout: layout });
}

/** The user picks another layout. Decks that would be hidden and are
 * playing stop (after asking), and the tempo master and crossfader are put
 * right. False: the user said no, nothing changed. The caller saves. */
export async function changeLayout(layout: PlayerLayout): Promise<boolean> {
  const count = deckCount(layout);
  const hidden = decks.map((d, i) => (i >= count && d.playing ? i : -1)).filter((i) => i >= 0);
  if (hidden.length) {
    const one = hidden.length === 1;
    const names = hidden.map(letter);
    const list = one ? names[0] : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
    const shown = count === 1 ? "one deck" : "two decks";
    const ok = await ask(
      `${one ? "Deck" : "Decks"} ${list} ${one ? "is" : "are"} playing. With ${shown} ${one ? "it" : "they"} would play on out of sight, so ${one ? "it stops" : "they stop"}.`,
      { title: `Stop ${one ? "deck" : "decks"} ${list}?`, kind: "warning", okLabel: `Stop ${one ? "deck" : "decks"} ${list}` },
    );
    if (!ok) return false;
    for (const i of hidden) await pause(i);
  }
  // A deck that stays leads: one that's playing, else A.
  if (view.master !== null && view.master >= count) {
    const next = decks.findIndex((d, i) => i < count && d.playing && d.loaded);
    await setMaster(next >= 0 ? next : decks[0].loaded ? 0 : null);
  }
  // No crossfader with one deck: it mustn't stay to one side, muting A.
  if (count === 1 && view.crossfader !== 0) await setCrossfader(0);
  view.layout = layout;
  return true;
}

/** Load a track the user asked for into `deck`: shows the deck if needed,
 * and asks before replacing a track that's playing. */
export async function loadInto(deck: number, trackId: number) {
  if (deck >= deckCount()) await setLayout(deck > 1 ? "quad" : "double");
  const d = decks[deck];
  if (d.playing) {
    const ok = await ask(`Deck ${letter(deck)} is playing "${d.loaded?.track.title ?? ""}". Replace it?`, {
      title: "Load into a playing deck?",
      kind: "warning",
      okLabel: "Load",
    });
    if (!ok) return;
  }
  return load(deck, trackId);
}

/** Load into the first shown deck that isn't playing, else deck A. */
export function loadAuto(trackId: number) {
  const free = decks.findIndex((d, i) => i < deckCount() && !d.playing);
  return loadInto(Math.max(0, free), trackId);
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

/** While something plays, check the audio output really runs; explain if
 * it doesn't (instead of a silent, frozen player). */
export async function checkAudio() {
  try {
    const s = await audioStatus();
    // Said even while the output runs: that deck can't be heard.
    if (s?.deck_problem) {
      view.audioProblem = `${s.deck_problem.charAt(0).toUpperCase()}${s.deck_problem.slice(1)}. Choose its outputs in Settings → Audio.`;
      return;
    }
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

/** Load a track into a deck, cued at its first memory cue, or where the
 * sound starts (snapped to a nearby beat) if it has none. */
export async function load(deck: number, trackId: number) {
  const d = decks[deck];
  d.loading = true;
  d.error = "";
  try {
    await deckActionWait({ type: "load", deck, track_id: trackId });
  } catch (e) {
    d.error = String(e);
    d.loading = false;
  }
}

export const play = (deck: number) => deckAction({ type: "play", deck });
export const pause = (deck: number) => deckAction({ type: "pause", deck });
export const togglePlay = (deck: number) => deckAction({ type: "toggle_play", deck });

export async function seek(deck: number, ms: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  // Shown at once; Rust confirms.
  d.positionMs = Math.max(0, Math.min(ms, d.loaded.duration_ms));
  d.polledAt = performance.now();
  await deckAction({ type: "seek", deck, position_ms: d.positionMs });
}

/** CUE pressed / released (CDJ-style, see krate_core::deck). */
export const cueDown = (deck: number) => deckAction({ type: "cue_down", deck });
export const cueUp = (deck: number) => deckAction({ type: "cue_up", deck });

/** Hot cue: jump there and play (as on a CDJ). */
export const hotCue = (deck: number, ms: number) => deckAction({ type: "hot_cue", deck, position_ms: ms });

/** Hand on the waveform: the track follows the hand (scratching). */
export async function scratchStart(deck: number) {
  const d = decks[deck];
  if (!d.loaded) return;
  d.positionMs = livePosition(d);
  d.scratching = true;
  await deckAction({ type: "scratch_start", deck });
}

export async function scratchMove(deck: number, ms: number) {
  const d = decks[deck];
  if (!d.loaded || !d.scratching) return;
  d.positionMs = Math.max(0, Math.min(ms, d.loaded.duration_ms));
  d.polledAt = performance.now();
  await deckAction({ type: "scratch_move", deck, position_ms: d.positionMs });
}

/** Let go: playback carries on from here if the deck was playing. */
export const scratchEnd = (deck: number) => deckAction({ type: "scratch_end", deck });

// Knobs and faders show their new value at once, so dragging stays smooth.

export async function setVolume(deck: number, volume: number) {
  decks[deck].volume = volume;
  await deckAction({ type: "set_volume", deck, volume });
}

export async function setGain(deck: number, knob: number) {
  decks[deck].gain = knob;
  await deckAction({ type: "set_gain", deck, knob });
}

export async function setCrossfader(position: number) {
  view.crossfader = position;
  await deckAction({ type: "set_crossfader", position });
}

export const setPfl = (deck: number, on: boolean) => deckAction({ type: "set_pfl", deck, on });

export async function setCueMix(mix: number) {
  view.cueMix = mix;
  await deckAction({ type: "set_cue_mix", mix });
}

export async function setHeadphoneVolume(volume: number) {
  view.headphoneVolume = volume;
  await deckAction({ type: "set_headphone_volume", volume });
}

// ---------------------------------------------------------------------------
// Mixing: tempo, nudge, keylock, key sync, beat sync, master, EQ
// ---------------------------------------------------------------------------

export async function setTempo(deck: number, tempo: number) {
  const d = decks[deck];
  if (d.sync && view.master !== deck) return; // follows the master
  d.tempo = tempo;
  if (!d.playing) d.speed = tempo;
  await deckAction({ type: "set_tempo", deck, tempo });
}

export const setTempoRange = (deck: number, range: number) => deckAction({ type: "set_tempo_range", deck, range });
export const nudge = (deck: number, direction: number) => deckAction({ type: "nudge", deck, direction });
export const setKeylock = (deck: number, on: boolean) => deckAction({ type: "set_keylock", deck, on });
export const setKeyShift = (deck: number, semitones: number) => deckAction({ type: "set_key_shift", deck, semitones });
export const setKeySync = (deck: number, on: boolean) => deckAction({ type: "set_key_sync", deck, on });

/** The key a deck sounds in now (with key shift, and the tempo's pitch
 * change if keylock is off). */
export function soundingKey(deck: number): Key | null {
  const d = decks[deck];
  const key = parseKey(d.loaded?.track.musical_key);
  if (!key) return null;
  const tempoShift = d.keylock ? 0 : speedSemitones(d.tempo);
  return shiftKey(key, d.keyShift + tempoShift);
}

/** The SYNC button: with "Shift disables sync" (Settings), Shift+click
 * switches sync off and a plain click only switches it on. */
export const syncButton = (deck: number, shift: boolean) => deckAction({ type: "sync_button", deck, shift });
export const setSync = (deck: number, on: boolean) => deckAction({ type: "set_sync", deck, on });
export const setMaster = (deck: number | null) => deckAction({ type: "set_master", deck });

export async function setEq(deck: number, band: number, knob: number) {
  decks[deck].eq[band] = knob;
  await deckAction({ type: "set_eq", deck, band, knob });
}

/** After switching the audio output (Settings), the engine restarts: load
 * every deck's track again where it was (paused) with its tempo, keylock,
 * key, sync, EQ and volume. */
export async function reconnectAudio() {
  await deckActionWait({ type: "reconnect" });
  await refreshOutput();
}

/** What the audio output offers: as the running engine has it, or going by
 * Settings while it hasn't started. */
export async function refreshOutput() {
  try {
    const s = await audioStatus();
    if (s) {
      view.externalMixer = s.external_mixer;
      view.headphones = s.headphones;
      void checkAudio();
      return;
    }
    const set = await getSettings();
    view.externalMixer = set.output_mode === "external" && set.deck_a_channels !== set.deck_b_channels;
    view.headphones = !view.externalMixer && set.cue_channels !== null && set.cue_channels !== set.output_channels;
  } catch {
    // Keep what's shown.
  }
}

/** Switch the EQ model (Settings); knobs go back to the centre. */
export async function setMixerModel(id: string) {
  view.mixerModel = id;
  await deckAction({ type: "reset_eq" });
}

// ---------------------------------------------------------------------------
// Editing cues and beatgrids (saved in OpenCrate only)
// ---------------------------------------------------------------------------

/** Hot cue colours, A-H, for the menus: each exactly one of Rekordbox's cue
 * colours (the same list as in krate_core::deck, which names the pads). */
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
  rememberQuantize(on);
  void deckAction({ type: "set_quantize", on });
}

function rememberQuantize(on: boolean) {
  view.quantize = on;
  try {
    localStorage.setItem("krate-quantize", on ? "1" : "0");
  } catch {
    // Session only.
  }
}

/** Save a deck's edits now if a save is still waiting (e.g. before
 * writing them to a DJ app). */
export const flushEdits = (deck: number) => deckActionWait({ type: "flush_edits", deck });

/** These files' edits are in their DJ libraries now. */
export const settleEdits = (locations: string[]) => deckAction({ type: "edits_settled", locations });

/** The grid's tempo near `ms`, rounded to 0.01 BPM. */
function gridBpm(deck: number, ms: number): number | null {
  const bpm = bpmAt(beatsOf[deck], ms);
  return bpm === null ? null : Math.round(bpm * 100) / 100;
}

/** Set hot cue `slot` (0-7) where the deck is now. */
export const setHotCue = (deck: number, slot: number) => deckAction({ type: "set_hot_cue", deck, slot });
export const deleteCue = (deck: number, cue: Cue) => deckAction({ type: "delete_cue", deck, cue });
export const setCueColor = (deck: number, cue: Cue, color: Rgb) => deckAction({ type: "set_cue_color", deck, cue, color });
export const renameCue = (deck: number, cue: Cue, name: string) => deckAction({ type: "rename_cue", deck, cue, name });

const memories = (d: DeckView) => (d.loaded?.track.cues ?? []).filter((c) => c.slot === null);

/** The memory cue the deck is parked on (within 30 ms), if any. */
export function memoryHere(deck: number): Cue | null {
  const d = decks[deck];
  const pos = livePosition(d);
  return memories(d).find((c) => Math.abs(Math.max(0, c.position_ms) - pos) < 30) ?? null;
}

/** MEMORY: store a memory cue here, or delete the one the deck is parked on. */
export const toggleMemoryCue = (deck: number) => deckAction({ type: "toggle_memory_cue", deck });

/** CALL: jump to the previous / next memory cue and make it the cue point. */
export const callMemory = (deck: number, direction: -1 | 1) => deckAction({ type: "call_memory", deck, direction });

// Beatgrid tools

/** Move the grid earlier (negative) or later by `ms`. */
export const gridShift = (deck: number, ms: number) => deckAction({ type: "grid_shift", deck, ms });
/** Make the playhead a downbeat (beat 1 of a bar). */
export const gridDownbeatHere = (deck: number) => deckAction({ type: "grid_downbeat_here", deck });
/** Set a steady tempo, keeping the beat nearest the playhead in place. */
export const gridSetBpm = (deck: number, bpm: number) => deckAction({ type: "grid_set_bpm", deck, bpm });

/** The tempo the grid has at the playhead. */
export function gridBpmHere(deck: number): number | null {
  return gridBpm(deck, livePosition(decks[deck]));
}

/** Go back to the DJ library's own cues, loops or grid (forgets OpenCrate's
 * edits of that part). */
export const revertEdits = (deck: number, part: EditPart) => deckActionWait({ type: "revert_edits", deck, part });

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

/** The loop's length in beats (to the nearest 1/32), if there's a grid. */
export function loopBeatsOf(deck: number, loop: { start: number; end: number }): number | null {
  const a = beatIndexAt(beatsOf[deck], loop.start);
  const b = beatIndexAt(beatsOf[deck], loop.end);
  if (a === null || b === null) return null;
  return Math.round((b - a) * 32) / 32;
}

export const loopIn = (deck: number) => deckAction({ type: "loop_in", deck });
export const loopOut = (deck: number) => deckAction({ type: "loop_out", deck });
export const reloopExit = (deck: number) => deckAction({ type: "reloop_exit", deck });
export const autoLoop = (deck: number, beats: number) => deckAction({ type: "auto_loop", deck, beats });
export const resizeLoop = (deck: number, factor: 0.5 | 2) => deckAction({ type: "resize_loop", deck, factor });

/** Call a saved loop: jump to its start and loop it. */
export const callLoop = (deck: number, l: Loop) => deckAction({ type: "call_loop", deck, start_ms: l.start_ms, end_ms: l.end_ms });

/** Jump to a cue from the cue list: stopped, it becomes the cue point. */
export const callCue = (deck: number, c: Cue) => deckAction({ type: "call_cue", deck, position_ms: c.position_ms });

/** Save the deck's loop with the track (once per spot). */
export const saveLoop = (deck: number) => deckAction({ type: "save_loop", deck });

/** Is the deck's loop saved with the track already? */
export function loopSaved(deck: number): boolean {
  const d = decks[deck];
  const lp = d.loop;
  return !!lp && (d.loaded?.track.loops ?? []).some((l) => Math.abs(l.start_ms - lp.start) < 1 && Math.abs(l.end_ms - lp.end) < 1);
}

export const deleteLoop = (deck: number, loop: Loop) => deckAction({ type: "delete_loop", deck, saved: loop });
export const renameLoop = (deck: number, loop: Loop, name: string) => deckAction({ type: "rename_loop", deck, saved: loop, name });
export const setLoopColor = (deck: number, loop: Loop, color: Rgb) => deckAction({ type: "set_loop_color", deck, saved: loop, color });
