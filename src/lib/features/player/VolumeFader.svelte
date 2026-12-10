<script lang="ts">
  // A vertical channel fader, drawn like the tempo fader. Drag the cap or
  // anywhere on the slot (Shift: fine), scroll, or use the arrow keys.
  interface Props {
    /** 0 (silent) .. 1 (full). */
    value: number;
    /** Half the strip's height, in the middle of it. */
    short?: boolean;
    /** A hardware mixer sets the volume. */
    disabled?: boolean;
    onchange: (value: number) => void;
  }
  let { value, short = false, disabled = false, onchange }: Props = $props();

  let slot: HTMLDivElement | undefined = $state();

  function set(v: number) {
    if (disabled) return;
    const next = Math.round(Math.max(0, Math.min(1, v)) * 100) / 100;
    if (next !== value) onchange(next);
  }

  let drag: { y: number; start: number; height: number } | null = null;
  function down(e: PointerEvent) {
    if (!slot) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.focus();
    el.setPointerCapture(e.pointerId);
    const rect = slot.getBoundingClientRect();
    // Grabbing the slot away from the cap jumps the cap there first.
    const capY = rect.bottom - value * rect.height;
    const start = Math.abs(e.clientY - capY) > 8 ? (rect.bottom - e.clientY) / rect.height : value;
    set(start);
    drag = { y: e.clientY, start: Math.max(0, Math.min(1, start)), height: rect.height };
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const fine = e.shiftKey ? 0.25 : 1;
    set(drag.start + ((drag.y - e.clientY) / drag.height) * fine);
  }
  function up() {
    drag = null;
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    set(value - Math.sign(e.deltaY) * (e.shiftKey ? 0.01 : 0.05));
  }
  function key(e: KeyboardEvent) {
    const step = e.shiftKey ? 0.01 : 0.05;
    if (e.key === "ArrowUp" || e.key === "ArrowRight") set(value + step);
    else if (e.key === "ArrowDown" || e.key === "ArrowLeft") set(value - step);
    else if (e.key === "Home") set(0);
    else if (e.key === "End") set(1);
    else return;
    e.preventDefault();
  }
</script>

<div class="column" class:short class:disabled>
<div
  class="fader"
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-disabled={disabled}
  aria-label="Volume"
  aria-orientation="vertical"
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={Math.round(value * 100)}
  aria-valuetext="{Math.round(value * 100)} %"
  title={disabled ? "External mixer: set the volume on your mixer" : `Volume: ${Math.round(value * 100)} %`}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  onwheel={wheel}
  onkeydown={key}
>
  <div class="slot" bind:this={slot}>
    {#each [0, 0.25, 0.5, 0.75, 1] as t (t)}
      <span class="tick" style:bottom="{t * 100}%"></span>
    {/each}
    <div class="groove"></div>
    <div class="cap" style:bottom="{value * 100}%"><span class="line"></span></div>
  </div>
</div>
<span class="label">Vol.</span>
</div>

<style>
  .column {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    width: 20px;
  }
  .disabled {
    opacity: 0.4;
  }
  .disabled .fader {
    cursor: default;
  }
  .label {
    font-size: 9px;
    line-height: 11px;
    color: var(--muted);
    white-space: nowrap;
  }
  .fader {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    width: 20px;
    /* Room for half a cap above and below the travel. */
    padding: 6px 0;
    box-sizing: border-box;
    cursor: ns-resize;
    touch-action: none;
    user-select: none;
    border-radius: 4px;
  }
  .short .fader {
    flex: none;
    height: 50%;
    min-height: 48px;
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
    left: 0;
    right: 0;
    height: 1px;
    margin-bottom: -0.5px;
    background: var(--muted);
    opacity: 0.5;
  }
  .groove {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 50%;
    width: 4px;
    margin-left: -2px;
    border-radius: 2px;
    background: #050506;
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.9),
      0 1px 0 rgba(255, 255, 255, 0.06);
  }
  .cap {
    position: absolute;
    left: 0;
    right: 0;
    height: 12px;
    margin-bottom: -6px;
    display: flex;
    align-items: center;
    border-radius: 3px;
    background: linear-gradient(#4a4c52, #8a8d94 45%, #6a6d74 55%, #3e4045);
    box-shadow:
      0 2px 3px rgba(0, 0, 0, 0.6),
      inset 0 1px 0 rgba(255, 255, 255, 0.25);
  }
  .line {
    width: 100%;
    height: 2px;
    background: #f4f4f6;
  }
</style>
