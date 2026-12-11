// What the decks show about DVS. Nothing is read while DVS is off.
import { listen } from "@tauri-apps/api/event";
import { dvsConfig, dvsStatus, type DvsSignal, type DvsStatus } from "./api";

export const dvs = $state({ enabled: false, status: null as DvsStatus | null });

let watchers = 0;
let timer: ReturnType<typeof setInterval> | null = null;

function sync() {
  const wanted = dvs.enabled && watchers > 0;
  if (wanted && !timer) {
    timer = setInterval(async () => {
      if (document.hidden) return;
      try {
        dvs.status = await dvsStatus(false);
      } catch {
        // The next one will tell.
      }
    }, 150);
  } else if (!wanted && timer) {
    clearInterval(timer);
    timer = null;
    dvs.status = null;
  }
}

async function readEnabled() {
  try {
    dvs.enabled = (await dvsConfig()).enabled;
  } catch {
    dvs.enabled = false;
  }
  sync();
}

export function initDvs() {
  void readEnabled();
  void listen("dvs-changed", () => void readEnabled());
}

/** Keep the status current while something shows it; returns "stop". */
export function watchStatus(): () => void {
  watchers += 1;
  sync();
  return () => {
    watchers -= 1;
    sync();
  };
}

export const STATE_TEXT: Record<DvsSignal["state"], string> = {
  no_signal: "No signal",
  position: "Position",
  speed_only: "Speed only",
  lead_in: "Lead-in",
  internal: "Internal",
  record_end: "Record end",
};

/** The record's speed as a pitch fader says it: 0 % is normal, ◀ backwards. */
export function speedText(speed: number): string {
  if (Math.abs(speed) < 0.02) return "Stopped";
  const pitch = (Math.abs(speed) - 1) * 100;
  return `${speed < 0 ? "◀ " : ""}${pitch >= -0.05 ? "+" : "−"}${Math.abs(pitch).toFixed(1)} %`;
}
