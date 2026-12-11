<script lang="ts">
  // "EDITED": the loaded track's cues, loops or grid aren't in the DJ
  // library yet; click to go back to the library's own.
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { decks, revertEdits } from "./playback.svelte";

  interface Props {
    deck: number;
    /** Just a pencil, where there's no room for the word. */
    short?: boolean;
  }
  let { deck, short = false }: Props = $props();
  const track = $derived(decks[deck].loaded?.track ?? null);
  const edited = $derived(track ? track.edited.cues || track.edited.loops || track.edited.beatgrid : false);

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function open(e: MouseEvent) {
    if (!track) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      x: r.left,
      y: r.bottom + 4,
      items: [
        { label: "Use the library's cues again", action: () => revertEdits(deck, "cues"), disabled: !track.edited.cues },
        { label: "Use the library's loops again", action: () => revertEdits(deck, "loops"), disabled: !track.edited.loops },
        { label: "Use the library's beatgrid again", action: () => revertEdits(deck, "beatgrid"), disabled: !track.edited.beatgrid },
      ],
    };
  }
</script>

{#if edited}
  <button class="tag" onclick={open} title="Cues, loops or beatgrid edited here and not in your DJ library yet: saved into it automatically (when its app is closed). Click to undo." aria-label="Edited">{short ? "✎" : "EDITED"}</button>
{/if}
{#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}

<style>
  .tag {
    flex: none;
    height: 18px;
    padding: 0 6px;
    font: inherit;
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 0.05em;
    border: 1px solid var(--accent);
    border-radius: var(--pb-radius);
    color: var(--accent);
    background: none;
    cursor: pointer;
  }
</style>
