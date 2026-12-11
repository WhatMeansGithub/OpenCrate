// What can be done with a track from the list. Other features add actions
// here (the player adds "Load to Deck A/B" and double-click), so the
// library doesn't depend on them and works without them.
import type { Component } from "svelte";
import type { Source } from "$lib/api";
import type { MenuItem } from "$lib/ContextMenu.svelte";


export interface TrackAction {
  /** Menu label (may depend on state, e.g. "(playing)"). */
  label: () => string;
  hint?: () => string | undefined;
  /** Left out of the menu while this says false. */
  shown?: () => boolean;
  /** `trackId` is the one right-clicked; `trackIds` all the selected
   * tracks (just that one when it isn't part of a selection). */
  run: (trackId: number, trackIds: number[]) => void;
}

/** A menu item with a submenu built when the menu opens (`x`, `y` is where
 * the menu was opened, for dialogs that appear there). */
export interface TrackSubmenu {
  label: (trackIds: number[]) => string;
  hint?: () => string | undefined;
  items: (trackId: number, trackIds: number[], x: number, y: number) => MenuItem[] | Promise<MenuItem[]>;
}

/** A small mark next to a library in the sidebar (e.g. "backed up"); it
 * draws nothing for libraries it has nothing to say about. */
export type SourceMark = Component<{ source: Source }>;

const marks: SourceMark[] = [];

export function addSourceMark(mark: SourceMark) {
  marks.push(mark);
}

export function sourceMarks(): SourceMark[] {
  return marks;
}

const submenus: TrackSubmenu[] = [];

/** Add an item with a submenu to the track list's right-click menu. */
export function addTrackSubmenu(...items: TrackSubmenu[]) {
  submenus.push(...items);
}

export function trackSubmenus(): TrackSubmenu[] {
  return submenus;
}

const menu: TrackAction[] = [];
let primary: ((trackId: number) => void) | null = null;

/** Add items to the track list's right-click menu. */
export function addTrackActions(...actions: TrackAction[]) {
  menu.push(...actions);
}

/** What double-clicking a track does. */
export function setPrimaryTrackAction(run: (trackId: number) => void) {
  primary = run;
}

export function trackMenu(): TrackAction[] {
  return menu;
}

export function runPrimaryTrackAction(trackId: number) {
  primary?.(trackId);
}

/** Saves one field of one track, for editing right in the list (the Edit
 * feature registers it; without it, cells aren't editable). `field` is a
 * column's name ("title", "artist", "album", "genre", "label", "year"). */
export type InlineEdit = (trackId: number, field: string, value: string) => Promise<void>;

let inlineEdit: InlineEdit | null = null;

export function setInlineEdit(save: InlineEdit) {
  inlineEdit = save;
}

export function getInlineEdit(): InlineEdit | null {
  return inlineEdit;
}
