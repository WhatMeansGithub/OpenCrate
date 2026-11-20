// How a feature plugs into the app. Each feature folder has a `feature.ts`
// describing itself; `index.ts` lists them. Removing a feature means
// deleting its folder and its line in `index.ts` (and its Rust side).
import type { Component } from "svelte";
import type { Settings } from "$lib/api";

/** What the app offers a feature's screen. */
export interface AppContext {
  /** Re-import libraries that changed (after a feature wrote to them). */
  refreshLibraries: () => Promise<void>;
  /** Go to another tab (e.g. "backups"), optionally a section of it. */
  show: (tab: string, section?: string) => void;
  /** Screens other features add inside a tab (e.g. Player Preferences inside Sync), in order. */
  subTabs: (parent: string) => SubTab[];
}

/** A screen a feature adds inside another feature's tab. */
export interface SubTab {
  /** The tab it goes in (a feature's id, e.g. "sync"). */
  parent: string;
  /** Its own id: `ctx.show(parent, id)` opens it. */
  id: string;
  label: string;
  order: number;
  component: Component<TabProps>;
}

export interface TabProps {
  ctx: AppContext;
  /** Section to open, when another feature asked for one. */
  section?: string;
}

export interface SettingsPageProps {
  settings: Settings;
  save: (next: Settings) => Promise<void>;
}

/** What a setup step gets: the current settings and a way to save them. */
export interface SetupStepProps {
  settings: Settings;
  save: (next: Settings) => Promise<void>;
  /** First run on a fresh install (false for "Run setup again"). */
  fresh: boolean;
}

/** One screen of the first-run setup dialog. Kept short: only choices most people want to make once. */
export interface SetupStep {
  id: string;
  title: string;
  /** One line under the title: what this decides. */
  blurb: string;
  order: number;
  component: Component<SetupStepProps>;
}

export interface FeatureUI {
  /** Same id as on the Rust side (`features::FEATURES`). */
  id: string;
  /** A main screen with a tab in the header. */
  tab?: { label: string; order: number; component: Component<TabProps> };
  /** Screens inside another feature's tab (a second row of buttons there). */
  subTabs?: SubTab[];
  /** Pages in Settings (listed after the core ones). */
  settingsPages?: { id: string; name: string; hint: string; order: number; component: Component<SettingsPageProps> }[];
  /** Screens of the first-run setup dialog (see `SetupWizard`); each saves its choices as they are made. */
  setupSteps?: SetupStep[];
  /** Shown along the bottom of the window (gets the open tab's id). */
  panel?: Component<{ page: string; ctx: AppContext }>;
  /** Runs once at startup while the feature is on (register hooks here). */
  init?: () => void;
}
