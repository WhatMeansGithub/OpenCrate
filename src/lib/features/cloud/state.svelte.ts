// Kept outside the settings page, so leaving it while a task runs and coming
// back still shows it (the status bar shows progress either way).
import { cloudStatus, type CloudStatus } from "./api";

export const cloud = $state({
  /** The running task ("" = none): "backup", "restore", "delete", "connect". */
  busy: "",
  /** What the last task said. */
  note: "",
  /** How each library stands, for the sidebar and the settings page. */
  status: null as CloudStatus | null,
});

let timer: ReturnType<typeof setTimeout> | undefined;

/** Ask for the status again, shortly (several changes in a row ask once). */
export function refreshStatus(ms = 500) {
  clearTimeout(timer);
  timer = setTimeout(() => {
    cloudStatus()
      .then((s) => {
        cloud.status = s;
      })
      .catch(() => {
        cloud.status = null;
      });
  }, ms);
}
