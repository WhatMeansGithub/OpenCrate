// Dragging inside the window, done with pointer events instead of HTML5
// drag and drop. Tauri's native file drop (Finder / Explorer files) and
// HTML5 drags can't both work in the same window on macOS, so the window
// keeps native file drop on and everything we drag ourselves lives here.
//
// - `dragSource` (Svelte action): press and move on an element to drag its
//   payload; a ghost label follows the pointer. Esc cancels.
// - `dropZone` (Svelte action): an element that accepts some payloads. The
//   innermost zone under the pointer that accepts the payload gets
//   `over` while hovering, `leave` when the pointer goes, `drop` on release.
// - `dragScroll` (Svelte action): a scrolling list that scrolls by itself
//   while a drag is near its top or bottom edge.

export type DragPayload =
  /** Tracks from a list: `id` is the pressed one, `locations` all dragged. */
  | { kind: "tracks"; id: number; locations: string[]; label: string }
  /** Music files and folders on disk (the folder browser), which may not be
   * in OpenCrate yet. `id`: the pressed one's track, when it is. */
  | { kind: "files"; id: number | null; paths: string[]; label: string }
  /** A playlist or folder in the sidebar. */
  | { kind: "playlist"; sourceId: number; path: string; label: string }
  /** A column header in the track list. */
  | { kind: "column"; key: string; label: string };

export interface Point {
  x: number;
  y: number;
}

export interface DropOptions {
  accepts(payload: DragPayload): boolean;
  /** The pointer is over the zone (called again on every move). */
  over?(payload: DragPayload, at: Point, node: HTMLElement): void;
  /** The pointer left the zone, or the drag ended without a drop here. */
  leave?(): void;
  drop(payload: DragPayload, at: Point, node: HTMLElement): void;
}

export interface SourceOptions {
  /** What to drag, or `null` for no drag. Asked when the pointer has moved. */
  payload(e: PointerEvent): DragPayload | null;
  /** Called when the drag starts and when it ends (dropped or not). */
  start?(payload: DragPayload): void;
  end?(): void;
  /** Presses starting on a matching element never start a drag. */
  ignore?: string;
}

/** What's being dragged now (`null` when nothing is), for display state. */
export const drag = $state<{ payload: DragPayload | null }>({ payload: null });

const THRESHOLD = 5; // px moved before a press becomes a drag
const EDGE = 36; // px from a list's edge where it starts to scroll
const zones = new Map<HTMLElement, { current: DropOptions }>();
const scrollers = new Set<HTMLElement>();

let ghost: HTMLElement | null = null;
let hover: { node: HTMLElement; options: DropOptions } | null = null;
let pointer: Point = { x: 0, y: 0 };
let frame = 0;
let finish: ((dropped: boolean) => void) | null = null;

function makeGhost(payload: DragPayload): HTMLElement {
  const el = document.createElement("div");
  el.textContent = payload.label;
  // Inline styles: it lives outside every component's scoped CSS.
  Object.assign(el.style, {
    position: "fixed",
    left: "0",
    top: "0",
    zIndex: "100000",
    pointerEvents: "none",
    maxWidth: "320px",
    padding: "4px 10px",
    borderRadius: "6px",
    font: "13px system-ui, sans-serif",
    whiteSpace: "nowrap",
    overflow: "hidden",
    textOverflow: "ellipsis",
    color: "var(--text, #fff)",
    background: "var(--accent-bg, #2a4a8a)",
    border: "1px solid var(--accent, #4c8dff)",
    boxShadow: "0 4px 14px rgba(0, 0, 0, 0.4)",
    opacity: "0.92",
  });
  document.body.appendChild(el);
  return el;
}

function moveGhost() {
  if (ghost) ghost.style.transform = `translate(${pointer.x + 14}px, ${pointer.y + 14}px)`;
}

/** The innermost zone under the pointer that takes this payload. */
function zoneAt(payload: DragPayload) {
  let el = document.elementFromPoint(pointer.x, pointer.y) as HTMLElement | null;
  while (el) {
    const zone = zones.get(el);
    if (zone && zone.current.accepts(payload)) return { node: el, options: zone.current };
    el = el.parentElement;
  }
  return null;
}

/** Every frame of a drag: scroll a list near its edge, then update the
 * zone under the pointer (it may have changed without the pointer moving). */
function tick() {
  const payload = drag.payload;
  if (!payload) return;
  for (const list of scrollers) {
    const r = list.getBoundingClientRect();
    if (pointer.x < r.left || pointer.x > r.right) continue;
    const fromTop = pointer.y - r.top;
    const fromBottom = r.bottom - pointer.y;
    if (fromTop >= 0 && fromTop < EDGE) list.scrollTop -= Math.ceil(((EDGE - fromTop) / EDGE) * 14);
    else if (fromBottom >= 0 && fromBottom < EDGE) list.scrollTop += Math.ceil(((EDGE - fromBottom) / EDGE) * 14);
  }
  const now = zoneAt(payload);
  if (hover && hover.node !== now?.node) hover.options.leave?.();
  hover = now;
  now?.options.over?.(payload, pointer, now.node);
  frame = requestAnimationFrame(tick);
}

function begin(payload: DragPayload) {
  drag.payload = payload;
  ghost = makeGhost(payload);
  moveGhost();
  document.body.classList.add("dragging");
  window.getSelection()?.removeAllRanges();
  frame = requestAnimationFrame(tick);
}

function end(dropped: boolean) {
  const payload = drag.payload;
  cancelAnimationFrame(frame);
  const target = hover;
  hover = null;
  drag.payload = null;
  ghost?.remove();
  ghost = null;
  document.body.classList.remove("dragging");
  if (dropped && payload && target) target.options.drop(payload, pointer, target.node);
  target?.options.leave?.();
}

export function dragSource(node: HTMLElement, initial: SourceOptions) {
  let options = initial;

  function down(e: PointerEvent) {
    if (e.button !== 0 || drag.payload || (options.ignore && (e.target as HTMLElement).closest(options.ignore))) return;
    const startAt = { x: e.clientX, y: e.clientY };
    let started: DragPayload | null = null;

    const move = (ev: PointerEvent) => {
      pointer = { x: ev.clientX, y: ev.clientY };
      if (!started) {
        if (Math.hypot(pointer.x - startAt.x, pointer.y - startAt.y) < THRESHOLD) return;
        started = options.payload(ev);
        if (!started) return stop();
        options.start?.(started);
        begin(started);
        finish = (dropped) => {
          end(dropped);
          options.end?.();
          // The click that follows letting go over the same element is
          // not meant (it would select or sort).
          const swallow = (c: Event) => c.stopPropagation();
          window.addEventListener("click", swallow, { capture: true, once: true });
          setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
        };
      }
      moveGhost();
    };
    const up = () => {
      stop();
      finish?.(true);
      finish = null;
    };
    const key = (ev: KeyboardEvent) => {
      if (ev.key !== "Escape" || !started) return;
      stop();
      finish?.(false);
      finish = null;
    };
    function stop() {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      window.removeEventListener("keydown", key, true);
    }
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    window.addEventListener("keydown", key, true);
  }

  node.addEventListener("pointerdown", down);
  return {
    update(next: SourceOptions) {
      options = next;
    },
    destroy() {
      node.removeEventListener("pointerdown", down);
    },
  };
}

export function dropZone(node: HTMLElement, initial: DropOptions) {
  const zone = { current: initial };
  zones.set(node, zone);
  return {
    update(next: DropOptions) {
      zone.current = next;
      if (hover?.node === node) hover.options = next;
    },
    destroy() {
      if (hover?.node === node) hover = null;
      zones.delete(node);
    },
  };
}

export function dragScroll(node: HTMLElement) {
  scrollers.add(node);
  return {
    destroy() {
      scrollers.delete(node);
    },
  };
}
