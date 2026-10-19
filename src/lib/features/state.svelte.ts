// Starts the features (once, at startup). All of today's features are core
// and always on; downloadable modules will be switched here later.
import { ALL_FEATURES } from "./index";
import type { FeatureUI } from "./types";

let started = false;

export function loadFeatures() {
  if (started) return;
  started = true;
  for (const f of ALL_FEATURES) f.init?.();
}

/** The features' UI parts (tabs, settings pages, panels). */
export function activeFeatures(): FeatureUI[] {
  return ALL_FEATURES;
}
