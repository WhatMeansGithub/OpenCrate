// Controls other features add to a deck's panel (e.g. DVS's mode switch).
// Register in a feature's `init`, so the player needn't know the feature.
import type { Component } from "svelte";

export const deckWidgets: Component<{ deck: number }>[] = [];

export function addDeckWidget(widget: Component<{ deck: number }>) {
  deckWidgets.push(widget);
}
