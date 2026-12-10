// OpenCrate's own confirmation dialog, in the app's look. `ask` has the same
// shape as the Tauri dialog plugin's, which showed the system's dialog.
// `ConfirmDialog.svelte` (mounted once, in the main page) draws it.

export interface AskOptions {
  title?: string;
  kind?: "info" | "warning" | "error";
  okLabel?: string;
  cancelLabel?: string;
}

export interface Question extends AskOptions {
  message: string;
  answer: (yes: boolean) => void;
}

/** Questions waiting for an answer; the first is on screen. */
export const questions = $state<Question[]>([]);

/** Ask the user to confirm; resolves true only if they press the OK button. */
export function ask(message: string, options: AskOptions = {}): Promise<boolean> {
  return new Promise((resolve) => {
    questions.push({
      ...options,
      message,
      answer: (yes) => {
        questions.shift();
        resolve(yes);
      },
    });
  });
}
