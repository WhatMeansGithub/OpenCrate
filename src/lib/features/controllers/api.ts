// IPC wrappers for the DJ controllers feature.
import { invoke } from "@tauri-apps/api/core";

export interface ControllerDevice {
  /** The device's port name. */
  port: string;
  /** The mapping running now. */
  running: string | null;
  /** "auto", "off", "file:<name>" or "own:<path>". */
  choice: string;
  /** What "auto" picks. */
  auto: string | null;
  /** A USB HID controller: no picker or MIDI learn. */
  hid: boolean;
  problem: string | null;
}

export interface ControllersStatus {
  enabled: boolean;
  devices: ControllerDevice[];
}

export interface MappingOption {
  value: string;
  name: string;
  /** Made with MIDI learn. */
  own: boolean;
}

/** Something MIDI learn can assign. */
export interface ControllerFunction {
  control: string;
  group: string;
  label: string;
}

/** The library knob and buttons of a controller. */
export type Browse =
  | { kind: "move"; steps: number }
  | { kind: "playlist"; steps: number }
  | { kind: "focus"; steps: number }
  | { kind: "switch" }
  | { kind: "enter" }
  | { kind: "back" }
  | { kind: "toggle" };

export const controllersStatus = () => invoke<ControllersStatus>("controllers_status");
export const controllersSetEnabled = (on: boolean) => invoke<ControllersStatus>("controllers_set_enabled", { on });
export const controllersRescan = () => invoke<void>("controllers_rescan");
export const controllersSetChoice = (port: string, choice: string) => invoke<void>("controllers_set_choice", { port, choice });
export const controllersMappings = () => invoke<MappingOption[]>("controllers_mappings");
export const controllersDeleteMapping = (value: string) => invoke<void>("controllers_delete_mapping", { value });
export const controllersFunctions = () => invoke<ControllerFunction[]>("controllers_functions");
export const learnStart = (port: string, control: string) => invoke<void>("controllers_learn_start", { port, control });
/** Null while no control has been moved yet. */
export const learnPoll = () => invoke<{ before: string[] } | null>("controllers_learn_poll");
export const learnStop = () => invoke<void>("controllers_learn_stop");
/** Load a library track into `deck`, or the first deck that isn't playing,
 * of the `decks` the player shows. */
export const controllerLoad = (deck: number | null, trackId: number, play: boolean, decks: number) =>
  invoke<void>("controller_load", { deck, trackId, play, decks });
