// Which features are on: built into this Krate and not switched off in
// Settings → Features (asked from the Rust side at startup).
import { invoke } from "@tauri-apps/api/core";
import { ALL_FEATURES } from "./index";
import type { FeatureUI } from "./types";

export interface FeatureInfo {
  id: string;
  name: string;
  description: string;
  optional: boolean;
  built: boolean;
  enabled: boolean;
}

export const featureList = $state({ items: [] as FeatureInfo[], loaded: false });

const listFeatures = () => invoke<FeatureInfo[]>("features");
const setFeatureEnabledIpc = (id: string, enabled: boolean) => invoke<void>("set_feature_enabled", { id, enabled });

let started = new Set<string>();

/** Ask which features are on, and start the ones that are (once each). */
export async function loadFeatures() {
  try {
    featureList.items = await listFeatures();
  } catch {
    // Keep everything on if the list can't be read.
    featureList.items = ALL_FEATURES.map((f) => ({ id: f.id, name: f.id, description: "", optional: true, built: true, enabled: true }));
  }
  featureList.loaded = true;
  for (const f of activeFeatures()) {
    if (!started.has(f.id)) {
      started.add(f.id);
      f.init?.();
    }
  }
}

export function isOn(id: string): boolean {
  return featureList.items.find((f) => f.id === id)?.enabled ?? false;
}

/** The UI parts of the features that are on. */
export function activeFeatures(): FeatureUI[] {
  return ALL_FEATURES.filter((f) => isOn(f.id));
}

/** Switch an optional feature on or off. Turning one off hides it right
 * away; parts that already started (e.g. track list actions) go on the
 * next start. */
export async function setFeatureEnabled(id: string, enabled: boolean) {
  await setFeatureEnabledIpc(id, enabled);
  await loadFeatures();
}
