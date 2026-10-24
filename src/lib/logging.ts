// The window's side of OpenCrate's log file: errors in the page and resources
// the content security policy blocked are written there too, so a copied
// log (Settings → About) shows them.
import { invoke } from "@tauri-apps/api/core";

export const logFromUi = (level: "info" | "warn" | "error", message: string) =>
  invoke<void>("log_from_ui", { level, message }).catch(() => {});

/** The end of the log, with OpenCrate's version and system on top. */
export const logTail = () => invoke<string>("log_tail");

export const openLogFolder = () => invoke<void>("open_log_folder");

let watching = false;

/** Record page errors, unhandled promise failures and CSP violations. */
export function watchErrors() {
  if (watching || typeof window === "undefined") return;
  watching = true;
  window.addEventListener("error", (e) => {
    const where = e.filename ? ` (${e.filename.split("/").pop()}:${e.lineno})` : "";
    void logFromUi("error", `page error: ${e.message}${where}`);
  });
  window.addEventListener("unhandledrejection", (e) => {
    const reason = e.reason instanceof Error ? e.reason.message : String(e.reason);
    void logFromUi("warn", `unhandled: ${reason}`);
  });
  // How long the window took to come up (startup speed, for bug reports).
  const ready = () => void logFromUi("info", `window ready in ${Math.round(performance.now())} ms`);
  if (document.readyState === "complete") ready();
  else window.addEventListener("load", ready, { once: true });
  document.addEventListener("securitypolicyviolation", (e) => {
    void logFromUi("warn", `blocked by the security policy: ${e.effectiveDirective} ${e.blockedURI || "(inline)"}`);
  });
}
