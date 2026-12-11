<script lang="ts">
  // The crossfader between the left decks (A, and C with four) and the
  // right ones (B, D), drawn like the channel faders. Drag, scroll or arrow keys (Shift: fine); double-click centres.
  import { setCrossfader, view } from "./playback.svelte";

  let slot: HTMLDivElement | undefined = $state();
  const value = $derived(view.crossfader);
  const four = $derived(view.layout === "quad");

  function set(v: number) {
    let next = Math.round(Math.max(-1, Math.min(1, v)) * 100) / 100;
    if (Math.abs(next) < 0.03) next = 0; // centre detent
    if (next !== view.crossfader) void setCrossfader(next);
  }

  let drag: { x: number; start: number; width: number } | null = null;
  function down(e: PointerEvent) {
    if (!slot) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.focus();
    el.setPointerCapture(e.pointerId);
    const rect = slot.getBoundingClientRect();
    // Grabbing the slot away from the cap jumps the cap there first.
    const capX = rect.left + ((value + 1) / 2) * rect.width;
    const start = Math.abs(e.clientX - capX) > 8 ? ((e.clientX - rect.left) / rect.width) * 2 - 1 : value;
    set(start);
    drag = { x: e.clientX, start: Math.max(-1, Math.min(1, start)), width: rect.width };
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const fine = e.shiftKey ? 0.25 : 1;
    set(drag.start + ((e.clientX - drag.x) / drag.width) * 2 * fine);
  }
  function up() {
    drag = null;
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    // Shift turns the wheel sideways on some systems.
    set(value - Math.sign(e.deltaY || e.deltaX) * (e.shiftKey ? 0.02 : 0.1));
  }
  function key(e: KeyboardEvent) {
    const step = e.shiftKey ? 0.02 : 0.1;
    if (e.key === "ArrowUp" || e.key === "ArrowRight") set(value + step);
    else if (e.key === "ArrowDown" || e.key === "ArrowLeft") set(value - step);
    else if (e.key === "Home") set(-1);
    else if (e.key === "End") set(1);
    else if (e.key === "0") set(0);
    else return;
    e.preventDefault();
  }
</script>

<div class="row">
  <span class="ends"><span class="letter" data-deck="0">A</span>{#if four}<span class="letter" data-deck="2">C</span>{/if}</span>
  <div
    class="fader"
    role="slider"
    tabindex="0"
    aria-label="Crossfader"
    aria-valuemin={-1}
    aria-valuemax={1}
    aria-valuenow={value}
    title="Crossfader: left {four ? 'decks A and C' : 'deck A'}, right {four ? 'decks B and D' : 'deck B'}. Double-click to centre."
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    ondblclick={() => set(0)}
    onwheel={wheel}
    onkeydown={key}
  >
    <div class="slot" bind:this={slot}>
      {#each [0, 0.5, 1] as t (t)}
        <span class="tick" style:left="{t * 100}%"></span>
      {/each}
      <div class="groove"></div>
      <div class="cap" style:left="{(value + 1) * 50}%"><span class="line"></span></div>
    </div>
  </div>
  <span class="ends"><span class="letter" data-deck="1">B</span>{#if four}<span class="letter" data-deck="3">D</span>{/if}</span>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .letter {
    font-size: 10px;
    font-weight: 700;
    color: var(--deck);
  }
  .ends {
    display: flex;
    gap: 2px;
  }
  .fader {
    flex: 1;
    display: flex;
    height: 20px;
    /* Room for half a cap left and right of the travel. */
    padding: 0 6px;
    cursor: ew-resize;
    touch-action: none;
    user-select: none;
    border-radius: 4px;
  }
  .fader:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .slot {
    position: relative;
    flex: 1;
  }
  .tick {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    margin-left: -0.5px;
    background: var(--muted);
    opacity: 0.5;
  }
  .groove {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 4px;
    margin-top: -2px;
    border-radius: 2px;
    background: #050506;
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.9),
      0 1px 0 rgba(255, 255, 255, 0.06);
  }
  .cap {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 12px;
    margin-left: -6px;
    display: flex;
    justify-content: center;
    border-radius: 3px;
    background: linear-gradient(to right, #4a4c52, #8a8d94 45%, #6a6d74 55%, #3e4045);
    box-shadow:
      0 2px 3px rgba(0, 0, 0, 0.6),
      inset 0 1px 0 rgba(255, 255, 255, 0.25);
  }
  .line {
    width: 2px;
    height: 100%;
    background: #f4f4f6;
  }
</style>
