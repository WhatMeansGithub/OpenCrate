// What happens when the window is closed (close button, Alt+F4, or the app
// menu's Quit): warn while work is running, then install a waiting update.
//
// There must be only ONE `onCloseRequested` listener: Tauri closes the window
// after each listener that didn't object, so a second one would close it
// despite the first.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "$lib/dialog.svelte";
import { runningWork } from "$lib/status.svelte";
import { installOnClose } from "$lib/updates.svelte";

let asking = false;

export function startCloseGuard(): void {
  getCurrentWindow()
    .onCloseRequested(async (event) => {
      const work = runningWork();
      if (!work) {
        await installOnClose();
        return;
      }
      // Keep the window open while asking, then close it ourselves.
      event.preventDefault();
      if (asking) return;
      asking = true;
      const quit = await ask(
        `${work}\n\nQuitting now stops this before it's finished. If it was writing to a library, that library may be only partly updated; the backup made before writing is under Backups.`,
        { title: "OpenCrate is still working", kind: "warning", okLabel: "Quit anyway", cancelLabel: "Keep working" },
      );
      asking = false;
      if (quit) await getCurrentWindow().destroy();
    })
    .catch(() => {});
}
