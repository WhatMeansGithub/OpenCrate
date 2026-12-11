<script lang="ts">
  // A tempo (pitch) fader drawn like the one on a DJ deck: a recessed slot
  // with a scale, a ridged fader cap, and a green "0" light at 0 % with a
  // centre click. Drag the cap or anywhere on the slot (Shift: fine),
  // scroll, or use the arrow keys; double-click returns to 0 %.
  interface Props {
    /** Percent, -range..range. */
    value: number;
    range: number;
    disabled?: boolean;
    title?: string;
    onchange: (percent: number) => void;
    /** Upright, faster towards the bottom as on a deck. */
    vertical?: boolean;
  }
  let { value, range, disabled = false, title = "", onchange, vertical = false }: Props = $props();

  // Where the cap sits, 0..1 (clamped: sync can push past the range).
  const pos = $derived(Math.max(0, Math.min(1, (value + range) / (2 * range))));
  const atZero = $derived(Math.abs(value) < 0.005);
  const ticks = [-1, -0.75, -0.5, -0.25, 0, 0.25, 0.5, 0.75, 1];

  let slot: HTMLDivElement | undefined = $state();

  function set(percent: number) {
    let v = Math.max(-range, Math.min(range, percent));
    // Centre click, like the detent on a hardware fader.
    if (Math.abs(v) < range * 0.012) v = 0;
    v = Math.round(v * 100) / 100;
    if (v !== value) onchange(v);
  }

  // Position along the fader: down or to the right.
  const along = (e: PointerEvent) => (vertical ? e.clientY : e.clientX);
  let drag: { at: number; start: number; length: number } | null = null;
  function down(e: PointerEvent) {
    if (disabled || !slot) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.focus();
    el.setPointerCapture(e.pointerId);
    const rect = slot.getBoundingClientRect();
    // Grabbing the slot away from the cap jumps the cap there first.
    const from = vertical ? rect.top : rect.left;
    const length = vertical ? rect.height : rect.width;
    const capAt = from + pos * length;
    // Upright faders are short: no jump, and a drag works like a knob's
    // (160 px for the whole range), so it stays exact.
    const start = !vertical && Math.abs(along(e) - capAt) > 10 ? ((along(e) - from) / length) * 2 * range - range : value;
    if (start !== value) set(start);
    drag = { at: along(e), start, length: vertical ? 160 : length };
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const fine = e.shiftKey ? 0.2 : 1;
    set(drag.start + ((along(e) - drag.at) / drag.length) * 2 * range * fine);
  }
  function up() {
    drag = null;
  }
  function wheel(e: WheelEvent) {
    if (disabled) return;
    e.preventDefault();
    set(value - Math.sign(e.deltaY || -e.deltaX) * (e.shiftKey ? 0.01 : 0.05));
  }
  function key(e: KeyboardEvent) {
    const step = e.shiftKey ? 0.01 : 0.05;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") set(value + step);
    else if (e.key === "ArrowLeft" || e.key === "ArrowDown") set(value - step);
    else if (e.key === "0" || e.key === "Home") set(0);
    else return;
    e.preventDefault();
  }
</script>

<div
  class="fader"
  class:vertical
  class:disabled
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label="Tempo"
  aria-valuemin={-range}
  aria-valuemax={range}
  aria-valuenow={value}
  aria-valuetext="{value >= 0 ? '+' : ''}{value.toFixed(2)} %"
  {title}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  ondblclick={() => !disabled && set(0)}
  onwheel={wheel}
  onkeydown={key}
>
  <span class="end">−</span>
  <div class="slot" bind:this={slot}>
    {#if !vertical}
      {#each ticks as t (t)}
        <span class="tick" class:major={t === 0 || Math.abs(t) === 1} class:half={Math.abs(t) === 0.5} style:left="{(t + 1) * 50}%"></span>
      {/each}
    {/if}
    <span class="zero" class:lit={atZero} title="0 %"></span>
    <div class="groove"></div>
    <div class="cap" style:left={vertical ? undefined : `${pos * 100}%`} style:top={vertical ? `${pos * 100}%` : undefined}>
      <span class="ridge"></span><span class="line"></span><span class="ridge"></span>
    </div>
  </div>
  <span class="end">+</span>
</div>

<style>
  .fader {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 90px;
    max-width: 220px;
    height: 30px;
    cursor: ew-resize;
    touch-action: none;
    user-select: none;
    border-radius: 4px;
  }
  .fader:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  /* Upright: no end marks or scale, just the slot, the cap and the 0 light. */
  .fader.vertical {
    flex: 1 1 0;
    min-width: 0;
    min-height: 28px;
    width: 100%;
    height: auto;
    justify-content: center;
    cursor: ns-resize;
  }
  .vertical .end {
    display: none;
  }
  .vertical .slot {
    flex: none;
    width: 26px;
    height: calc(100% - 12px);
  }
  .vertical .zero {
    left: 0;
    top: 50%;
    margin: -2.5px 0 0;
  }
  .vertical .groove {
    left: 50%;
    right: auto;
    top: 0;
    bottom: 0;
    width: 4px;
    height: auto;
    margin: 0 0 0 -2px;
  }
  .vertical .cap {
    left: 50%;
    width: 22px;
    height: 12px;
    margin: -6px 0 0 -11px;
    flex-direction: column;
    background: linear-gradient(#4a4c52, #8a8d94 45%, #6a6d74 55%, #3e4045);
  }
  .vertical .ridge {
    width: 12px;
    height: 1px;
  }
  .vertical .line {
    width: 18px;
    height: 2px;
  }
  .fader.disabled {
    opacity: 0.45;
    cursor: default;
  }
  .end {
    flex: none;
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    width: 7px;
    text-align: center;
  }
  .slot {
    position: relative;
    flex: 1;
    height: 100%;
  }
  /* Scale marks above and below the slot. */
  .tick {
    position: absolute;
    width: 1px;
    height: 4px;
    top: 2px;
    margin-left: -0.5px;
    background: var(--muted);
    opacity: 0.5;
    box-shadow: 0 20px 0 var(--muted);
  }
  .tick.half {
    height: 5px;
    opacity: 0.7;
  }
  .tick.major {
    height: 6px;
    top: 1px;
    opacity: 0.9;
    box-shadow: 0 22px 0 var(--muted);
  }
  /* The tempo-reset light at 0 %. */
  .zero {
    position: absolute;
    left: 50%;
    top: -2px;
    width: 5px;
    height: 5px;
    margin-left: -2.5px;
    border-radius: 50%;
    background: var(--border);
  }
  .zero.lit {
    background: #3ddc84;
    box-shadow: 0 0 5px #3ddc84;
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
  /* Fader cap: ridged sides and a white centre line. */
  .cap {
    position: absolute;
    top: 50%;
    width: 16px;
    height: 24px;
    margin: -12px 0 0 -8px;
    display: flex;
    align-items: center;
    justify-content: space-evenly;
    border-radius: 3px;
    background: linear-gradient(90deg, #4a4c52, #8a8d94 45%, #6a6d74 55%, #3e4045);
    box-shadow:
      0 2px 3px rgba(0, 0, 0, 0.6),
      inset 0 1px 0 rgba(255, 255, 255, 0.25);
  }
  .ridge {
    width: 1px;
    height: 14px;
    background: rgba(0, 0, 0, 0.35);
  }
  .line {
    width: 2px;
    height: 20px;
    background: #f4f4f6;
    border-radius: 1px;
  }
</style>
