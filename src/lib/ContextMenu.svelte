<script lang="ts">
  // A small right-click menu at a screen position. Closes on choosing an
  // item, clicking elsewhere, scrolling or Escape.
  import { onDestroy, onMount } from "svelte";

  export interface MenuItem {
    label: string;
    action: () => void;
    disabled?: boolean;
    hint?: string;
  }
  interface Props {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
  }
  let { x, y, items, onclose }: Props = $props();
  let menu: HTMLDivElement | undefined = $state();

  // Keep the menu inside the window.
  const pos = $derived.by(() => {
    const w = menu?.offsetWidth ?? 200;
    const h = menu?.offsetHeight ?? items.length * 30;
    return { left: Math.min(x, window.innerWidth - w - 4), top: Math.min(y, window.innerHeight - h - 4) };
  });

  function outside(e: Event) {
    if (menu && !menu.contains(e.target as Node)) onclose();
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onclose();
  }
  onMount(() => {
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", onclose, { passive: true });
    window.addEventListener("keydown", key);
    window.addEventListener("blur", onclose);
  });
  onDestroy(() => {
    window.removeEventListener("pointerdown", outside, true);
    window.removeEventListener("wheel", onclose);
    window.removeEventListener("keydown", key);
    window.removeEventListener("blur", onclose);
  });
</script>

<div class="menu" role="menu" bind:this={menu} style:left="{pos.left}px" style:top="{pos.top}px">
  {#each items as item (item.label)}
    <button
      role="menuitem"
      disabled={item.disabled}
      title={item.hint ?? ""}
      onclick={() => {
        onclose();
        item.action();
      }}
    >
      {item.label}
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 100;
    min-width: 180px;
    padding: 4px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: 0 8px 24px var(--shadow);
    font-size: 13px;
  }
  button {
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    padding: 6px 10px;
    border-radius: 5px;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    background: var(--accent-bg);
  }
  button:disabled {
    color: var(--muted);
    cursor: default;
  }
</style>
