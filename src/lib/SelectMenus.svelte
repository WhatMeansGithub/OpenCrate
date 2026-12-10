<script lang="ts">
  // Dropdowns everywhere in the app open the same way: a menu directly
  // below the control, as wide as it, with the current choice ticked.
  // (The system's own popup opens over the selected item, so its place
  // changes with every choice.) This listens for clicks on any <select>,
  // so screens keep using plain <select> elements, `bind:value` and
  // `onchange`; picking an item sets the value and sends the usual events.
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";

  let menu = $state<{ x: number; y: number; width: number; items: MenuItem[] } | null>(null);

  function open(select: HTMLSelectElement) {
    const r = select.getBoundingClientRect();
    const items: MenuItem[] = [...select.options].map((o) => ({
      label: o.text,
      disabled: o.disabled,
      checked: o.value === select.value,
      action: () => {
        if (select.value === o.value) return;
        select.value = o.value;
        select.dispatchEvent(new Event("input", { bubbles: true }));
        select.dispatchEvent(new Event("change", { bubbles: true }));
      },
    }));
    // Opens below the control; a menu too tall for the space is moved up
    // and scrolls (ContextMenu keeps it inside the window).
    menu = { x: r.left, y: r.bottom + 2, width: r.width, items };
  }

  function plain(e: Event): HTMLSelectElement | null {
    const t = e.target;
    if (!(t instanceof HTMLSelectElement)) return null;
    return t.disabled || t.multiple || t.size > 1 ? null : t;
  }
  function down(e: PointerEvent) {
    const s = plain(e);
    if (!s || e.button !== 0) return;
    e.preventDefault(); // no system popup
    s.focus();
    open(s);
  }
  function key(e: KeyboardEvent) {
    const s = plain(e);
    if (s && (e.key === " " || e.key === "Enter")) {
      e.preventDefault();
      open(s);
    }
  }
</script>

<svelte:window onpointerdowncapture={down} onkeydowncapture={key} />
{#if menu}
  <ContextMenu x={menu.x} y={menu.y} minWidth={menu.width} items={menu.items} onclose={() => (menu = null)} />
{/if}
