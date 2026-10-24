// The computer's battery: checked every 2 s while OpenCrate's window is
// visible (so plugging in or out shows right away; one check costs a few
// milliseconds), every 30 s while it's hidden, and when it comes back.
// Used by the battery display and the player's on-battery frame rate cap.
import { powerStatus, type Power } from "$lib/api";

export const power = $state<Power>({
  has_battery: false,
  percent: 0,
  plugged_in: true,
  charging: false,
  minutes_left: null,
  charged: false,
});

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
  let timer: ReturnType<typeof setTimeout> | undefined;
  const tick = async () => {
    await refresh();
    // A desktop without a battery: no need to keep checking often.
    const visible = document.visibilityState === "visible" && power.has_battery;
    timer = setTimeout(tick, visible ? 2_000 : 30_000);
  };
  void tick();
  const now = () => {
    clearTimeout(timer);
    void tick();
  };
  window.addEventListener("focus", now);
  document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && now());
}

/** True while running on battery. */
export const onBattery = () => power.has_battery && !power.plugged_in;
