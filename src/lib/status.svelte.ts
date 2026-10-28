// What OpenCrate is doing right now, shown in the status bar. Long-running
// actions wrap themselves in `track("Doing x…", promise)`.

/** `progress` is how far along (0-1), when known: the status bar then shows a bar with a percentage instead of a spinner. */
export const activity = $state<{ text: string; cancel: (() => void) | null; progress: number | null }>({ text: "", cancel: null, progress: null });

let running: { id: number; text: string; progress: number | null }[] = [];
let nextId = 0;
/** Work the app does by itself in the background (e.g. analysis): shown
 * when no action of the user's is running. */
let background = "";
let backgroundCancel: (() => void) | null = null;
let backgroundProgress: number | null = null;

const fraction = (done: number, total: number) => (total > 0 ? Math.min(1, Math.max(0, done / total)) : null);

/** Show (or, with "", clear) the background work's progress; with
 * `cancel` the status bar offers a stop button next to it. */
export function setBackgroundActivity(text: string, cancel: (() => void) | null = null, progress: number | null = null) {
  background = text;
  backgroundCancel = text ? cancel : null;
  backgroundProgress = text ? progress : null;
  if (!running.length) {
    activity.text = text;
    activity.cancel = backgroundCancel;
    activity.progress = backgroundProgress;
  }
}

/** The fraction `done` of `total` for the status bar's progress (null when unknown). */
export const progressOf = fraction;

/** Show `text` in the status bar until `work` settles; returns its result. */
export async function track<T>(text: string, work: Promise<T>): Promise<T> {
  const id = nextId++;
  running.push({ id, text, progress: null });
  activity.text = text;
  activity.cancel = null;
  activity.progress = null;
  try {
    return await work;
  } finally {
    running = running.filter((r) => r.id !== id);
    activity.text = running.at(-1)?.text ?? background;
    activity.cancel = running.length ? null : backgroundCancel;
    activity.progress = running.length ? (running.at(-1)?.progress ?? null) : backgroundProgress;
  }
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
