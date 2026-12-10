// Kept outside the settings page, so leaving it while a task runs and coming
// back still shows it (the status bar shows progress either way).
export const cloud = $state({
  /** The running task ("" = none): "backup", "restore", "delete", "connect". */
  busy: "",
  /** What the last task said. */
  note: "",
});
