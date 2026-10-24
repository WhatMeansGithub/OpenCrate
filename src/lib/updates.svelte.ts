// OpenCrate's self-updater (Tauri updater plugin). Releases publish a signed
// update plus `latest.json` to the public downloads repo; the app checks it,
// and only installs packages signed with OpenCrate's key.
//
// OpenCrate never restarts on its own: "auto" downloads in the background and
// installs when the user quits OpenCrate (or clicks Restart now); "notify" asks
// first. Installing is refused while OpenCrate is busy writing.
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getSettings, setSettings, type UpdateMode } from "$lib/api";
import { activity } from "$lib/status.svelte";

type State = "idle" | "checking" | "available" | "downloading" | "ready" | "installing" | "error";

export const updates = $state({
  state: "idle" as State,
  /** Version offered by the latest check, if newer than this one. */
  version: "",
  notes: "",
  /** Download progress, 0-1. */
  progress: 0,
  error: "",
  /** Result of the last manual check, for Settings. */
  message: "",
  mode: "notify" as UpdateMode,
  /** The user dismissed the banner for this session. */
  dismissed: false,
});

let pending: Update | null = null;

/** Development builds aren't installed apps; never auto-update them. */
const isDev = import.meta.env.DEV;

/** Check for an update. Manual checks ignore "skip this version". */
export async function checkForUpdates(manual = false): Promise<void> {
  if (updates.state === "checking" || updates.state === "downloading" || updates.state === "installing") return;
  const settings = await getSettings();
  updates.mode = settings.update_mode;
  if (!manual && (settings.update_mode === "off" || isDev)) return;
  updates.state = "checking";
  updates.error = "";
  updates.message = "";
  try {
    const update = await check();
    if (!update || (!manual && update.version === settings.skipped_update)) {
      updates.state = "idle";
      updates.message = update ? `OpenCrate ${update.version} is available (skipped).` : "OpenCrate is up to date.";
      if (update) remember(update);
      return;
    }
    remember(update);
    updates.state = "available";
    updates.dismissed = false;
    updates.message = `OpenCrate ${update.version} is available.`;
    if (settings.update_mode === "auto" && !isDev) await download();
  } catch (e) {
    // A new version can be out for some systems while this one's build is
    // still running (each platform is published when its build finishes).
    if (/platform.*not found/i.test(String(e))) {
      updates.state = "idle";
      updates.message = "A new version is on its way; the download for this computer isn't ready yet.";
      return;
    }
    updates.state = "error";
    updates.error = String(e);
    updates.message = `Couldn't check for updates: ${e}`;
  }
}

function remember(update: Update) {
  pending = update;
  updates.version = update.version;
  updates.notes = update.body ?? "";
}

/** Download the offered update (verified against OpenCrate's signing key). */
export async function download(): Promise<void> {
  const update = pending;
  if (!update) return;
  updates.state = "downloading";
  updates.progress = 0;
  let total = 0;
  let received = 0;
  try {
    await update.download((event) => {
      if (event.event === "Started") total = event.data.contentLength ?? 0;
      else if (event.event === "Progress") {
        received += event.data.chunkLength;
        updates.progress = total ? received / total : 0;
      }
    });
    updates.state = "ready";
  } catch (e) {
    updates.state = "error";
    updates.error = `Download failed: ${e}`;
  }
}

/** Whether installing now is safe (nothing is being written). */
export function canInstall(): boolean {
  return updates.state === "ready" && !activity.text && !isDev;
}

/** Install the downloaded update and restart OpenCrate. */
export async function installAndRestart(): Promise<void> {
  if (!pending || !canInstall()) return;
  updates.state = "installing";
  try {
    // On Windows the installer takes over and closes OpenCrate itself.
    await pending.install();
    await relaunch();
  } catch (e) {
    updates.state = "error";
    updates.error = `Install failed: ${e}`;
  }
}

/** Don't offer this version again (until a manual check). */
export async function skipThisVersion(): Promise<void> {
  const settings = await getSettings();
  await setSettings({ ...settings, skipped_update: updates.version });
  updates.dismissed = true;
  updates.state = "idle";
}

/** At startup: check after the first screen is up; in "auto" mode, install
 * a downloaded update when the window is closed. */
export function startUpdates(): void {
  setTimeout(() => checkForUpdates().catch(() => {}), 5000);
  getCurrentWindow()
    .onCloseRequested(async () => {
      if (updates.mode === "auto" && pending && canInstall()) {
        updates.state = "installing";
        try {
          await pending.install();
        } catch {
          // Quit anyway; the update is offered again next time.
        }
      }
    })
    .catch(() => {});
}
