// Svelte action: make an element a drop target for tracks dragged from
// the track list into `deck`. While a track hovers over it, the element
// gets the class "drop-hover".
import { dropZone } from "$lib/drag.svelte";
import { loadInto } from "./playback.svelte";

export function deckDrop(node: HTMLElement, deck: number) {
  let current = deck;
  const zone = dropZone(node, {
    accepts: (p) => p.kind === "tracks",
    over: () => node.classList.add("drop-hover"),
    leave: () => node.classList.remove("drop-hover"),
    drop: (p) => {
      if (p.kind === "tracks" && Number.isFinite(p.id) && p.id > 0) loadInto(current, p.id);
    },
  });
  return {
    update(next: number) {
      current = next;
    },
    destroy: zone.destroy,
  };
}
