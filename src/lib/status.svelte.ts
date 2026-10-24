// What OpenCrate is doing right now, shown in the status bar. Long-running
// actions wrap themselves in `track("Doing x…", promise)`.

export const activity = $state({ text: "" });

let running: { id: number; text: string }[] = [];
let nextId = 0;

/** Show `text` in the status bar until `work` settles; returns its result. */
export async function track<T>(text: string, work: Promise<T>): Promise<T> {
  const id = nextId++;
  running.push({ id, text });
  activity.text = text;
  try {
    return await work;
  } finally {
    running = running.filter((r) => r.id !== id);
    activity.text = running.at(-1)?.text ?? "";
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
