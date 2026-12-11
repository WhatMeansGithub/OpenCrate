<script lang="ts">
  // Hot cues A-H, lit in their colour when set (like the pads on a CDJ or
  // SC6000): click to jump and play, or to set an empty one; right-click to
  // change it. A thin strip over a deck's controls, or pads (four decks).
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { CUE_COLORS, decks, deleteCue, hotCue, letter, setCueColor, setHotCue } from "./playback.svelte";
  import type { Cue } from "$lib/features/player/api";

  interface Props {
    deck: number;
    pads?: boolean;
  }
  let { deck, pads = false }: Props = $props();
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);
  const hotCues = $derived(Array.from({ length: 8 }, (_, slot) => track?.cues.find((c) => c.slot === slot) ?? null));
  const cueColor = (c: { color: { r: number; g: number; b: number } | null }) =>
    c.color ? `rgb(${c.color.r},${c.color.g},${c.color.b})` : "#3ddc84";

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function cueMenu(e: MouseEvent, slot: number, hc: Cue | null) {
    e.preventDefault();
    if (!d.loaded) return;
    const items: MenuItem[] = hc
      ? [
          { label: `Delete hot cue ${letter(slot)}`, action: () => deleteCue(deck, hc) },
          { label: `Move hot cue ${letter(slot)} here`, action: () => setHotCue(deck, slot) },
          { label: "Name it…", action: () => (d.cueList = true), hint: "In the cue list" },
          ...CUE_COLORS.map((c) => ({ label: `Colour: ${c.name}`, action: () => setCueColor(deck, hc, c.color) })),
        ]
      : [{ label: `Set hot cue ${letter(slot)} here`, action: () => setHotCue(deck, slot) }];
    menu = { x: e.clientX, y: e.clientY, items };
  }
</script>

<div class="hotcues" class:pads role="group" aria-label="Hot cues">
  {#each hotCues as hc, slot (slot)}
    <button
      class="hc"
      class:set={hc}
      style={hc ? `--hc: ${cueColor(hc)}` : ""}
      disabled={!d.loaded}
      onpointerdown={(e) => e.button === 0 && (hc ? hotCue(deck, hc.position_ms) : setHotCue(deck, slot))}
      onclick={(e) => e.detail === 0 && (hc ? hotCue(deck, hc.position_ms) : setHotCue(deck, slot))}
      oncontextmenu={(e) => cueMenu(e, slot, hc)}
      title={hc
        ? `Hot cue ${letter(slot)}${hc.name ? `: ${hc.name}` : ""} (${fmt(hc.position_ms)}): click to jump and play, right-click to change`
        : `Hot cue ${letter(slot)}: click to set it here`}
    >
      {letter(slot)}{#if hc?.name && !pads}<span class="hcname">{hc.name}</span>{/if}
    </button>
  {/each}
</div>
{#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}

<style>
  .hotcues {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 3px;
  }
  .hc {
    box-shadow: none;
    height: 14px;
    padding: 0 5px;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
    font: inherit;
    font-size: 9px;
    font-weight: 700;
    line-height: 12px;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    min-width: 0;
    cursor: pointer;
  }
  .hc:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .hc:not(.set):not(:disabled):hover {
    border-color: var(--accent);
    color: var(--text);
  }
  .hc.set {
    background: var(--hc);
    border-color: var(--hc);
    color: #000;
    box-shadow: 0 0 6px color-mix(in srgb, var(--hc) 55%, transparent);
  }
  .hc.set:hover {
    filter: brightness(1.15);
  }
  .hc.set:active {
    filter: brightness(0.9);
  }
  .hcname {
    font-weight: 500;
    margin-left: 5px;
  }
  /* Pads: quieter, the cue's colour as a bar along the bottom. */
  .pads {
    gap: 2px;
  }
  .pads .hc {
    height: 26px;
    line-height: 22px;
    padding: 0;
    text-align: center;
    font-size: 11px;
  }
  .pads .hc.set {
    background: color-mix(in srgb, var(--hc) 16%, var(--bg));
    border-color: var(--border);
    border-bottom: 3px solid var(--hc);
    color: var(--text);
    box-shadow: none;
  }
</style>
