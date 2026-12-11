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

/** A deck's loaded track and its data (positions on the decoded audio). */
export interface TrackData {
  track: PlaybackTrack;
  duration_ms: number;
}

/** A loaded track's waveform. */
export interface Wave {
  /** Peak level per 1/150 s (0-255). */
  detail: number[];
  /** The same for bass, mids and highs, each scaled to its own peak. */
  bands: [number[], number[], number[]];
}

/** One deck as Rust has it (`krate_core::deck::DeckStatus`). */
export interface DeckStatus {
  loading: boolean;
  error: string;
  /** Bumped on every load. */
  version: number;
  /** Bumped when `track` changed. */
  data_rev: number;
  /** Bumped when cues or the grid were edited. */
  edit_rev: number;
  /** Only when it changed (or in a full snapshot). */
  track: TrackData | null;
  /** Only after a load (or in a full snapshot). */
  wave: Wave | null;
  playing: boolean;
  position_ms: number;
  /** Tempo fader (1 = 0 %); follows the master while synced. */
  tempo: number;
  /** Actual playback speed (tempo, nudge, sync corrections). */
  speed: number;
  tempo_range: number;
  /** Fractional beat number at the position, if the track has a grid. */
  beat: number | null;
  cue_ms: number;
  volume: number;
  gain: number;
  previewing: boolean;
  keep_playing: boolean;
  scratching: boolean;
  nudging: number;
  keylock: boolean;
  key_shift: number;
  key_sync: boolean;
  sync: boolean;
  eq: number[];
  loop: { start: number; end: number } | null;
  looping: boolean;
  loop_in_ms: number | null;
  loop_beats: number;
  /** Cued in the headphones. */
  pfl: boolean;
}

/** All decks at one moment: the `deck-changed` event. */
export interface DeckSnapshot {
  /** Rises with every snapshot, so a late one can be told apart. */
  seq: number;
  master: number | null;
  quantize: boolean;
  /** -1 (deck A) .. 1 (deck B). */
  crossfader: number;
  /** Headphones: 0 = cued decks .. 1 = the mix. */
  cue_mix: number;
  headphone_volume: number;
  /** Channel meters (1 = full scale), only in snapshots that read them. */
  levels: { rms: number; peak: number }[] | null;
  decks: DeckStatus[];
}

export type EditPart = "cues" | "loops" | "beatgrid";

/** Everything that can be asked of the decks (`krate_core::deck::DeckAction`).
 * Held buttons have a press and a release: cue_down / cue_up, and nudge with
 * a direction / with 0. */
export type DeckAction =
  | { type: "load"; deck: number; track_id: number }
  | { type: "play" | "pause" | "toggle_play" | "cue_down" | "cue_up"; deck: number }
  | { type: "seek" | "hot_cue" | "call_cue" | "scratch_move"; deck: number; position_ms: number }
  | { type: "hot_cue_pad" | "set_hot_cue"; deck: number; slot: number }
  | { type: "delete_cue"; deck: number; cue: Cue }
  | { type: "set_cue_color"; deck: number; cue: Cue; color: Rgb }
  | { type: "rename_cue"; deck: number; cue: Cue; name: string }
  | { type: "toggle_memory_cue" | "scratch_start" | "scratch_end"; deck: number }
  | { type: "call_memory"; deck: number; direction: -1 | 1 }
  | { type: "set_volume"; deck: number; volume: number }
  | { type: "set_gain"; deck: number; knob: number }
  | { type: "set_eq"; deck: number; band: number; knob: number }
  | { type: "reset_eq" | "reconnect" }
  | { type: "set_crossfader"; position: number }
  | { type: "set_pfl"; deck: number; on: boolean }
  | { type: "set_cue_mix"; mix: number }
  | { type: "set_headphone_volume"; volume: number }
  | { type: "set_tempo"; deck: number; tempo: number }
  | { type: "set_tempo_range"; deck: number; range: number }
  | { type: "nudge"; deck: number; direction: number }
  | { type: "set_keylock" | "set_key_sync" | "set_sync"; deck: number; on: boolean }
  | { type: "set_key_shift"; deck: number; semitones: number }
  | { type: "sync_button"; deck: number; shift: boolean }
  | { type: "set_master"; deck: number | null }
  | { type: "loop_in" | "loop_out" | "reloop_exit" | "save_loop" | "grid_downbeat_here" | "flush_edits"; deck: number }
  | { type: "auto_loop"; deck: number; beats: number }
  | { type: "resize_loop"; deck: number; factor: number }
  | { type: "call_loop"; deck: number; start_ms: number; end_ms: number }
  | { type: "delete_loop"; deck: number; saved: Loop }
  | { type: "rename_loop"; deck: number; saved: Loop; name: string }
  | { type: "set_loop_color"; deck: number; saved: Loop; color: Rgb }
  | { type: "grid_shift"; deck: number; ms: number }
  | { type: "grid_set_bpm"; deck: number; bpm: number }
  | { type: "revert_edits"; deck: number; part: EditPart }
  | { type: "edits_settled"; locations: string[] }
  | { type: "set_quantize"; on: boolean };

export const deckAction = (action: DeckAction) => invoke<void>("deck_action", { action });

/** Like `deckAction`, answering only when a slow one (load, reconnect,
 * revert) is done. */
export const deckActionWait = (action: DeckAction) => invoke<void>("deck_action_wait", { action });

export const deckSnapshot = () => invoke<DeckSnapshot>("deck_snapshot");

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

export interface AudioStatus {
  running: boolean;
  never_ran: boolean;
  error: string | null;
  /** Settings the device couldn't do (its own were used). */
  notice: string | null;
  /** A loaded deck that can't be heard (external mixer, no outputs for it). */
  deck_problem: string | null;
  /** Each deck has its own output: a hardware mixer does the mixing. */
  external_mixer: boolean;
  /** There is a headphone output. */
  headphones: boolean;
  uptime_ms: number;
}

/** Is the audio output running? null: the engine hasn't started yet. */
export const audioStatus = () => invoke<AudioStatus | null>("audio_status");

export const mixerModels = () => invoke<MixerModel[]>("mixer_models");
