// Svelte action: make an element a drop target for tracks dragged from
// the track list into `deck`. While a track hovers over it, the element
// gets the class "drop-hover".
import { dropZone } from "$lib/drag.svelte";
import { loadInto } from "./playback.svelte";

export function deckDrop(node: HTMLElement, deck: number) {
  let current = deck;
  const zone = dropZone(node, {
    // A file from the folder browser only once it is a song in OpenCrate.
    accepts: (p) => p.kind === "tracks" || (p.kind === "files" && p.id !== null),
    over: () => node.classList.add("drop-hover"),
    leave: () => node.classList.remove("drop-hover"),
    drop: (p) => {
      const id = p.kind === "tracks" || p.kind === "files" ? p.id : null;
      if (id !== null && Number.isFinite(id) && id > 0) loadInto(current, id);
    },
  });
  return {
    update(next: number) {
      current = next;
    },
    destroy: zone.destroy,
  };
}
