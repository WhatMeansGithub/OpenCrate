<script lang="ts">
  // A small right-click menu at a screen position. Closes on choosing an
  // item, clicking elsewhere, scrolling outside it or Escape. An item with
  // a `submenu` opens it beside itself on hover (or click); long menus
  // scroll.
  import { onDestroy, onMount } from "svelte";
  import Self from "./ContextMenu.svelte";

  export interface MenuItem {
    label: string;
    action?: () => void;
    disabled?: boolean;
    hint?: string;
    /** Shown with a tick (the current choice in a dropdown). */
    checked?: boolean;
    submenu?: MenuItem[];
  }
  interface Props {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
    /** A submenu: where it goes if it doesn't fit to the right of `x` (its
     * parent menu's left edge). The top menu listens for closing. */
    leftX?: number;
    /** At least this wide in px (a dropdown is as wide as its control). */
    minWidth?: number;
  }
  let { x, y, items, onclose, leftX, minWidth }: Props = $props();
  const nested = $derived(leftX !== undefined);
  let menu: HTMLDivElement | undefined = $state();
  /** The open submenu: its item and where it goes. */
  let open: { index: number; x: number; y: number; leftX: number } | null = $state(null);

  // Keep the menu inside the window (a submenu flips to the left).
  const pos = $derived.by(() => {
    const w = menu?.offsetWidth ?? 200;
    const h = menu?.offsetHeight ?? items.length * 30;
    const left = nested && x + w > window.innerWidth - 4 ? (leftX ?? x) - w : Math.min(x, window.innerWidth - w - 4);
    return { left: Math.max(4, left), top: Math.max(4, Math.min(y, window.innerHeight - h - 4)) };
  });

  function hover(e: MouseEvent, index: number, item: MenuItem) {
    if (open?.index === index) return;
    if (!item.submenu || item.disabled) {
      open = null;
      return;
    }
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    open = { index, x: r.right + 2, y: r.top - 5, leftX: r.left - 2 };
  }

  function outside(e: Event) {
    if (menu && !menu.contains(e.target as Node)) onclose();
  }
  function wheel(e: Event) {
    if (!menu?.contains(e.target as Node)) onclose();
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onclose();
  }
  onMount(() => {
    if (nested) return;
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", wheel, { passive: true });
    window.addEventListener("keydown", key);
    window.addEventListener("blur", onclose);
  });
  onDestroy(() => {
    if (nested) return;
    window.removeEventListener("pointerdown", outside, true);
    window.removeEventListener("wheel", wheel);
    window.removeEventListener("keydown", key);
    window.removeEventListener("blur", onclose);
  });
</script>

<!-- Submenus sit inside their parent's element, so a click in one isn't
     "outside" the top menu. -->
<div
  class="menu"
  role="menu"
  tabindex="-1"
  bind:this={menu}
  style:left="{pos.left}px"
  style:top="{pos.top}px"
  style:min-width={minWidth ? `${minWidth}px` : undefined}
  onscroll={() => (open = null)}
>
  {#each items as item, index (index)}
    <button
      role="menuitem"
      class:open={open?.index === index}
      disabled={item.disabled}
      title={item.hint ?? ""}
      aria-haspopup={item.submenu ? "menu" : undefined}
      onpointerenter={(e) => hover(e, index, item)}
      onclick={(e) => {
        if (item.submenu) {
          open = null;
          hover(e, index, item);
          return;
        }
        onclose();
        item.action?.();
      }}
    >
      {#if items.some((i) => i.checked !== undefined)}<span class="tick">{item.checked ? "✓" : ""}</span>{/if}
      <span class="label">{item.label}</span>
      {#if item.submenu}<span class="arrow">▸</span>{/if}
    </button>
  {/each}
  {#if open}
    {@const sub = items[open.index].submenu ?? []}
    <Self x={open.x} y={open.y} leftX={open.leftX} items={sub} {onclose} />
  {/if}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 300;
    min-width: 180px;
    max-width: 320px;
    max-height: calc(100vh - 8px);
    overflow-y: auto;
    padding: 4px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    box-shadow: 0 8px 24px var(--shadow);
    font-size: 13px;
  }
  button {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    padding: 6px 10px;
    border-radius: 3px;
    cursor: pointer;
  }
  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tick {
    width: 12px;
    color: var(--accent);
  }
  .arrow {
    color: var(--muted);
    font-size: 11px;
  }
  button:hover:not(:disabled),
  button.open {
    background: var(--accent-bg);
  }
  button:disabled {
    color: var(--muted);
    cursor: default;
  }
</style>
