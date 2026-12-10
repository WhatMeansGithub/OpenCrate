// IPC wrappers for the player feature (see $lib/api.ts for shared ones).
import { invoke } from "@tauri-apps/api/core";

export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export interface Cue {
  /** Hot cue slot (0 = A) or null for a memory cue. */
  slot: number | null;
  position_ms: number;
  name: string;
  color: Rgb | null;
}

export interface Loop {
  slot: number | null;
  start_ms: number;
  end_ms: number;
  name: string;
  color: Rgb | null;
}

export interface BeatMarker {
  position_ms: number;
  bpm: number;
  beats_per_bar: number;
  beat_number: number;
}

export interface PlaybackTrack {
  id: number;
  title: string;
  artist: string;
  location: string;
  bpm: number | null;
  musical_key: string | null;
  source_kind: string;
  cues: Cue[];
  loops: Loop[];
  beatgrid: BeatMarker[];
  /** Which parts come from edits made in OpenCrate. */
  edited: { cues: boolean; loops: boolean; beatgrid: boolean };
}

export interface DeckLoaded {
  track: PlaybackTrack;
  duration_ms: number;
  /** Peak level per 1/150 s (0-255). */
  detail: number[];
  /** The same for bass, mids and highs, each scaled to its own peak. */
  bands: [number[], number[], number[]];
}

export interface DeckState {
  loaded: boolean;
  playing: boolean;
  position_ms: number;
  duration_ms: number;
  /** Tempo fader (1 = 0 %); follows the master while synced. */
  tempo: number;
  /** Actual playback speed (tempo, nudge, sync corrections). */
  speed: number;
  /** Fractional beat number at the position, if the track has a grid. */
  beat: number | null;
  /** Channel meter since the last poll (1 = full scale), after gain and EQ,
   * before the volume fader. */
  rms: number;
  peak: number;
}

export const deckLoad = (deck: number, trackId: number) => invoke<DeckLoaded>("deck_load", { deck, trackId });

export const deckPlay = (deck: number) => invoke<void>("deck_play", { deck });

export const deckPause = (deck: number) => invoke<void>("deck_pause", { deck });

export const deckSeek = (deck: number, positionMs: number) => invoke<void>("deck_seek", { deck, positionMs });

export const deckSetVolume = (deck: number, volume: number) => invoke<void>("deck_set_volume", { deck, volume });

export const deckSetTempo = (deck: number, tempo: number) => invoke<void>("deck_set_tempo", { deck, tempo });

/** Hold a nudge: -1 slower, 1 faster, 0 let go. */
export const deckNudge = (deck: number, direction: number) => invoke<void>("deck_nudge", { deck, direction });

export const deckSetKeylock = (deck: number, on: boolean) => invoke<void>("deck_set_keylock", { deck, on });

export const deckSetKeyShift = (deck: number, semitones: number) =>
  invoke<void>("deck_set_key_shift", { deck, semitones });

export const deckSetSync = (deck: number, on: boolean, mode: string) => invoke<void>("deck_set_sync", { deck, on, mode });

export const deckSetSyncMode = (mode: string) => invoke<void>("deck_set_sync_mode", { mode });

export const deckSetMaster = (deck: number | null) => invoke<void>("deck_set_master", { deck });

/** Gain (trim) in dB. */
export const deckSetGain = (deck: number, db: number) => invoke<void>("deck_set_gain", { deck, db });

export const deckSetEq = (deck: number, band: number, knob: number) =>
  invoke<void>("deck_set_eq", { deck, band, knob });

/** One EQ band of a mixer model, top (highs) first. */
export interface MixerBand {
  label: string;
  /** Turning fully left silences the band. */
  kill: boolean;
  cut_db: number | null;
  boost_db: number;
}

export interface MixerModel {
  id: string;
  name: string;
  /** Where the figures come from. */
  note: string;
  bands: MixerBand[];
}

export interface OutputDevice {
  id: string;
  name: string;
  /** The system's current default output. */
  is_default: boolean;
}

export const audioOutputs = () => invoke<OutputDevice[]>("audio_outputs");

/** What an output device supports ("" = the system default). */
export interface OutputOptions {
  channels: number;
  sample_rates: number[];
  buffer: [number, number] | null;
}
export const audioOutputOptions = (device: string) => invoke<OutputOptions>("audio_output_options", { device });

/** Cues / beatgrid edited in OpenCrate for a track's file (null = the DJ
 * library's own). */
export interface TrackEdits {
  cues: Cue[] | null;
  loops: Loop[] | null;
  beatgrid: BeatMarker[] | null;
}

export const trackEditsSave = (trackId: number, edits: TrackEdits) =>
  invoke<void>("track_edits_save", { trackId, edits });

export const deckSetGrid = (deck: number, grid: BeatMarker[], durationMs: number) =>
  invoke<void>("deck_set_grid", { deck, grid, durationMs });

export interface AudioStatus {
  running: boolean;
  never_ran: boolean;
  error: string | null;
  /** Settings the device couldn't do (its own were used). */
  notice: string | null;
  uptime_ms: number;
}

/** Is the audio output running? null: the engine hasn't started yet. */
export const audioStatus = () => invoke<AudioStatus | null>("audio_status");

export const mixerModels = () => invoke<MixerModel[]>("mixer_models");

export const decksState = () => invoke<DeckState[]>("decks_state");

export const deckScratchStart = (deck: number) => invoke<void>("deck_scratch_start", { deck });

export const deckScratchMove = (deck: number, positionMs: number) =>
  invoke<void>("deck_scratch_move", { deck, positionMs });

export const deckScratchEnd = (deck: number) => invoke<void>("deck_scratch_end", { deck });

/** Loop between two positions (ms), or leave the loop (null). */
export const deckSetLoop = (deck: number, range: [number, number] | null) =>
  invoke<void>("deck_set_loop", { deck, range });
