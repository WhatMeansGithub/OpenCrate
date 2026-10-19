// What can be done with a track from the list. Other features add actions
// here (the player adds "Load to Deck A/B" and double-click), so the
// library doesn't depend on them and works without them.

/** Drag-and-drop type for tracks dragged from the track list. */
export const TRACK_MIME = "application/x-krate-track";

export interface TrackAction {
  /** Menu label (may depend on state, e.g. "(playing)"). */
  label: () => string;
  hint?: () => string | undefined;
  run: (trackId: number) => void;
}

const menu: TrackAction[] = [];
let primary: ((trackId: number) => void) | null = null;

/** Add items to the track list's right-click menu. */
export function addTrackActions(...actions: TrackAction[]) {
  menu.push(...actions);
}

/** What double-clicking a track does. */
export function setPrimaryTrackAction(run: (trackId: number) => void) {
  primary = run;
}

export function trackMenu(): TrackAction[] {
  return menu;
}

export function runPrimaryTrackAction(trackId: number) {
  primary?.(trackId);
}
