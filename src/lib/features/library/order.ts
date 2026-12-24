// The order of the libraries in the sidebar, as the user dragged them. It is
// only how they are shown, so it is kept in the window's own storage. Libraries
// are remembered by kind and path: that survives removing and importing one
// again, which gives it a new id.
import type { Source } from "$lib/api";

const KEY = "krate-library-order";

const keyOf = (s: Source) => `${s.kind}:${s.path}`;

export function savedOrder(): string[] {
  try {
    const value = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(value) ? value : [];
  } catch {
    return [];
  }
}

/** `sources` in the user's order; ones never placed keep theirs, at the end. */
export function inOrder(sources: Source[], order: string[]): Source[] {
  const rank = (s: Source) => {
    const i = order.indexOf(keyOf(s));
    return i < 0 ? order.length : i;
  };
  // `sort` is stable, so equal ranks stay as they came.
  return [...sources].sort((a, b) => rank(a) - rank(b));
}

/** Put `moved` just above or below `target`, remember the order and return it.
 * `shown` is the list as it is on screen. */
export function moveLibrary(shown: Source[], moved: number, target: number, below: boolean): string[] | null {
  const from = shown.find((s) => s.id === moved);
  if (!from || moved === target) return null;
  const rest = shown.filter((s) => s.id !== moved);
  const at = rest.findIndex((s) => s.id === target);
  if (at < 0) return null;
  rest.splice(below ? at + 1 : at, 0, from);
  const order = rest.map(keyOf);
  // Keep the places of libraries that aren't here right now.
  for (const key of savedOrder()) if (!order.includes(key)) order.push(key);
  try {
    localStorage.setItem(KEY, JSON.stringify(order));
  } catch {
    // The order then only lasts until OpenCrate quits.
  }
  return order;
}
