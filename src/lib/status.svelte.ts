// What OpenCrate is doing right now, shown in the status bar. Long-running
// actions wrap themselves in `track("Doing x…", promise)`.

export const activity = $state<{ text: string; cancel: (() => void) | null }>({ text: "", cancel: null });

let running: { id: number; text: string }[] = [];
let nextId = 0;
/** Work the app does by itself in the background (e.g. analysis): shown
 * when no action of the user's is running. */
let background = "";
let backgroundCancel: (() => void) | null = null;

/** Show (or, with "", clear) the background work's progress; with
 * `cancel` the status bar offers a stop button next to it. */
export function setBackgroundActivity(text: string, cancel: (() => void) | null = null) {
  background = text;
  backgroundCancel = text ? cancel : null;
  if (!running.length) {
    activity.text = text;
    activity.cancel = backgroundCancel;
  }
}

/** Show `text` in the status bar until `work` settles; returns its result. */
export async function track<T>(text: string, work: Promise<T>): Promise<T> {
  const id = nextId++;
  running.push({ id, text });
  activity.text = text;
  activity.cancel = null;
  try {
    return await work;
  } finally {
    running = running.filter((r) => r.id !== id);
    activity.text = running.at(-1)?.text ?? background;
    activity.cancel = running.length ? null : backgroundCancel;
  }
}

/** Update the text of the most recent activity (e.g. progress counts). */
export function setActivityText(text: string) {
  if (running.length) {
    running[running.length - 1].text = text;
    activity.text = text;
  }
}

/** Show `text` for a few seconds (when nothing else is running). */
export function flash(text: string, ms = 5000) {
  if (running.length) return;
  activity.text = text;
  setTimeout(() => {
    if (!running.length && activity.text === text) activity.text = "";
  }, ms);
}
