// Svelte action: make an element a drop target for tracks dragged from
// the track list into `deck`. While a track hovers over it, the element
// gets the class "drop-hover".
import { loadInto } from "./playback.svelte";
import { TRACK_MIME } from "$lib/features/library/actions";

export function deckDrop(node: HTMLElement, deck: number) {
  let current = deck;
  let depth = 0; // dragenter/leave fire for children too
  const isTrack = (e: DragEvent) => e.dataTransfer?.types.includes(TRACK_MIME) ?? false;

  function enter(e: DragEvent) {
    if (!isTrack(e)) return;
    e.preventDefault();
    depth++;
    node.classList.add("drop-hover");
  }
  function over(e: DragEvent) {
    if (!isTrack(e)) return;
    e.preventDefault(); // allows the drop
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
  }
  function leave(e: DragEvent) {
    if (!isTrack(e)) return;
    depth = Math.max(0, depth - 1);
    if (depth === 0) node.classList.remove("drop-hover");
  }
  function drop(e: DragEvent) {
    if (!isTrack(e)) return;
    e.preventDefault();
    depth = 0;
    node.classList.remove("drop-hover");
    const id = Number(e.dataTransfer?.getData(TRACK_MIME));
    if (Number.isFinite(id) && id > 0) loadInto(current, id);
  }
  node.addEventListener("dragenter", enter);
  node.addEventListener("dragover", over);
  node.addEventListener("dragleave", leave);
  node.addEventListener("drop", drop);
  return {
    update(next: number) {
      current = next;
    },
    destroy() {
      node.removeEventListener("dragenter", enter);
      node.removeEventListener("dragover", over);
      node.removeEventListener("dragleave", leave);
      node.removeEventListener("drop", drop);
    },
  };
}
