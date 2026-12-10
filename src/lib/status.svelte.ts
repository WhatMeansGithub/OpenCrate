// What OpenCrate is doing right now, shown in the status bar. Long-running
// actions wrap themselves in `track("Doing x…", promise, stop)`.
//
// RULE: every long-running task must be stoppable from the status bar (✕).
//  - Backend work that can stop (a flag checked between files): pass its stop
//    function as the third argument of `track`; the call then resolves with
//    what was done so far.
//  - Read-only work with no backend stop (scans, previews): use `trackRead`;
//    ✕ abandons the result (the call rejects with `Cancelled`, which callers
//    ignore with `isCancelled`).
//  - Work that changes files or libraries must only get a ✕ when the backend
//    can stop between items safely; never abandon a write.

/** `progress` is how far along (0-1), when known: the status bar then shows a bar with a percentage instead of a spinner. */
export const activity = $state<{ text: string; cancel: (() => void) | null; progress: number | null }>({ text: "", cancel: null, progress: null });

type Run = { id: number; text: string; progress: number | null; cancel: (() => void) | null; read: boolean };
let running: Run[] = [];
let nextId = 0;
/** Work the app does by itself in the background (e.g. analysis): shown
 * when no action of the user's is running. One entry per `key`, so two kinds
 * of background work don't wipe each other out; the one that started last is
 * shown. */
type Background = { text: string; cancel: (() => void) | null; progress: number | null };
const background = new Map<string, Background>();

const fraction = (done: number, total: number) => (total > 0 ? Math.min(1, Math.max(0, done / total)) : null);

/** Show (or, with "", clear) the background work's progress; with
 * `cancel` the status bar offers a stop button next to it. */
export function setBackgroundActivity(text: string, cancel: (() => void) | null = null, progress: number | null = null, key = "default") {
  // Setting an existing key keeps its place in the Map.
  if (text) background.set(key, { text, cancel, progress });
  else background.delete(key);
  if (!running.length) show();
}

/** The fraction `done` of `total` for the status bar's progress (null when unknown). */
export const progressOf = fraction;

/** Show the newest running action, or the background work when none runs. */
function show() {
  const top = running.at(-1) ?? [...background.values()].at(-1);
  activity.text = top?.text ?? "";
  activity.cancel = top?.cancel ?? null;
  activity.progress = top?.progress ?? null;
}

/** Show `text` in the status bar until `work` settles; returns its result.
 * With `stop`, the status bar offers ✕ that calls it. */
export async function track<T>(text: string, work: Promise<T>, stop: (() => void) | null = null, read = false): Promise<T> {
  const id = nextId++;
  running.push({ id, text, progress: null, cancel: stop, read });
  show();
  try {
    return await work;
  } finally {
    running = running.filter((r) => r.id !== id);
    show();
  }
}

/** What quitting now would interrupt (null: nothing). Read-only work and the
 * app's own background work can be dropped without asking. */
export function runningWork(): string | null {
  return running.findLast((r) => !r.read)?.text ?? null;
}

/** What a stopped `trackRead` rejects with. */
export class Cancelled extends Error {
  constructor() {
    super("Cancelled");
  }
}
export const isCancelled = (e: unknown): boolean => e instanceof Cancelled;

/** Like `track`, for read-only work the backend can't stop: ✕ gives up
 * waiting (the result is thrown away and the call rejects with `Cancelled`).
 * The backend may still finish the read; nothing is changed either way. */
export function trackRead<T>(text: string, work: Promise<T>, stop: (() => void) | null = null): Promise<T> {
  let giveUp: () => void = () => {};
  const gate = new Promise<never>((_, reject) => {
    giveUp = () => reject(new Cancelled());
  });
  return track(
    text,
    Promise.race([work, gate]),
    () => {
      stop?.();
      giveUp();
    },
    true,
  );
}

/** Update the text of the most recent activity (e.g. progress counts). */
export function setActivityText(text: string, progress: number | null = null) {
  if (running.length) {
    running[running.length - 1].text = text;
    running[running.length - 1].progress = progress;
    activity.text = text;
    activity.progress = progress;
  }
}

/** Show `text` for a few seconds (when nothing else is running). */
export function flash(text: string, ms = 5000) {
  if (running.length) return;
  activity.text = text;
  activity.progress = null;
  setTimeout(() => {
    if (!running.length && activity.text === text) activity.text = "";
  }, ms);
}
