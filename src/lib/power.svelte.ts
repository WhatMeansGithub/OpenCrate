// The computer's battery, checked every 30 s and when Krate's window comes
// back to the front. Used by the battery display and the player's
// on-battery frame rate cap.
import { powerStatus, type Power } from "$lib/api";

export const power = $state<Power>({ has_battery: false, percent: 0, plugged_in: true, charging: false, minutes_left: null });

let started = false;

async function refresh() {
  try {
    Object.assign(power, await powerStatus());
  } catch {
    // Keep the last known state.
  }
}

/** Start watching the battery (once; later calls do nothing). */
export function watchPower() {
  if (started) return;
  started = true;
  void refresh();
  setInterval(refresh, 30_000);
  window.addEventListener("focus", () => void refresh());
}

/** True while running on battery. */
export const onBattery = () => power.has_battery && !power.plugged_in;
