// The Tidy feature: library cleanup, plus Check USB stick.
import type { FeatureUI } from "$lib/features/types";
import SetupSafety from "./SetupSafety.svelte";
import TidyTab from "./TidyTab.svelte";
import TidySettings from "./TidySettings.svelte";

const tidy: FeatureUI = {
  id: "tidy",
  setupSteps: [{ id: "safety", title: "Safety", blurb: "What to keep before OpenCrate changes a file.", order: 20, component: SetupSafety }],
  tab: { label: "Tidy", order: 30, component: TidyTab },
  settingsPages: [{ id: "tidy", name: "Tidy & backups", hint: "Where changes go, file backups", order: 50, component: TidySettings }],
};
export default tidy;
