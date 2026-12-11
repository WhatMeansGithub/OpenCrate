<script lang="ts">
  // A rotary knob, -1..1 with a centre detent: drag up/down (Shift for
  // fine), scroll, arrow keys; double-click resets to the centre.
  interface Props {
    value: number;
    label: string;
    title?: string;
    disabled?: boolean;
    /** A smaller knob (the mixer between the decks). */
    small?: boolean;
    onchange: (value: number) => void;
  }
  let { value, label, title = "", disabled = false, small = false, onchange }: Props = $props();

  // -135° (fully left) .. 135° (fully right).
  const angle = $derived(value * 135);
  const rad = (deg: number) => ((deg - 90) * Math.PI) / 180;
  const R = 11;
  const point = (deg: number, r = R) => `${14 + r * Math.cos(rad(deg))} ${14 + r * Math.sin(rad(deg))}`;
  // The lit arc from the centre (12 o'clock) to the current position.
  const arc = $derived(
    Math.abs(angle) < 0.5 ? "" : `M ${point(0)} A ${R} ${R} 0 ${Math.abs(angle) > 180 ? 1 : 0} ${angle > 0 ? 1 : 0} ${point(angle)}`,
  );

  function set(v: number) {
    let next = Math.max(-1, Math.min(1, v));
    if (Math.abs(next) < 0.03) next = 0; // centre detent
    if (next !== value) onchange(next);
  }

  let drag: { y: number; start: number } | null = null;
  function down(e: PointerEvent) {
    if (disabled) return;
    // Don't start a text selection while dragging; keep keyboard focus.
    e.preventDefault();
    const el = e.currentTarget as SVGSVGElement;
    el.focus();
    el.setPointerCapture(e.pointerId);
    drag = { y: e.clientY, start: value };
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    // 160 px of travel for the whole range (4x finer with Shift).
    const per = e.shiftKey ? 640 : 160;
    set(drag.start + ((drag.y - e.clientY) / per) * 2);
  }
  function up() {
    drag = null;
  }
  function wheel(e: WheelEvent) {
    if (disabled) return;
    e.preventDefault();
    set(value - Math.sign(e.deltaY) * 0.05);
  }
  function key(e: KeyboardEvent) {
    const step = e.shiftKey ? 0.01 : 0.05;
    if (e.key === "ArrowUp" || e.key === "ArrowRight") set(value + step);
    else if (e.key === "ArrowDown" || e.key === "ArrowLeft") set(value - step);
    else if (e.key === "Home" || e.key === "0") set(0);
    else return;
    e.preventDefault();
  }
</script>

<div class="knob" class:disabled class:small {title}>
  <svg
    viewBox="0 0 28 28"
    width={small ? 22 : 28}
    height={small ? 22 : 28}
    role="slider"
    tabindex={disabled ? -1 : 0}
    aria-label={label}
    aria-valuemin={-1}
    aria-valuemax={1}
    aria-valuenow={value}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    ondblclick={() => !disabled && set(0)}
    onwheel={wheel}
    onkeydown={key}
  >
    <path d="M {point(-135)} A {R} {R} 0 1 1 {point(135)}" class="track" />
    {#if arc}<path d={arc} class="lit" class:boost={value > 0} />{/if}
    <circle cx="14" cy="14" r="7.5" class="cap" />
    <line x1="14" y1="14" x2={14 + 7 * Math.cos(rad(angle))} y2={14 + 7 * Math.sin(rad(angle))} class="pointer" />
  </svg>
  <span class="label">{label}</span>
</div>

<style>
  .knob {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 1px;
    width: 34px;
    user-select: none;
  }
  .knob.disabled {
    opacity: 0.4;
  }
  /* The caption tucks into the gap at the foot of the ring. */
  .small {
    gap: 0;
    width: 30px;
  }
  .small svg {
    display: block;
  }
  .small .label {
    font-size: 8px;
    line-height: 8px;
    margin-top: -3px;
    pointer-events: none;
  }
  svg {
    cursor: ns-resize;
    touch-action: none;
    border-radius: 50%;
  }
  svg:focus-visible {
    outline: 2px solid var(--accent);
  }
  .track,
  .lit {
    fill: none;
    stroke-width: 2.5;
    stroke-linecap: round;
  }
  .track {
    stroke: var(--border);
  }
  /* Cutting is blue, boosting red. */
  .lit {
    stroke: var(--accent);
  }
  .lit.boost {
    stroke: var(--danger);
  }
  .cap {
    fill: var(--bg);
    stroke: var(--border);
  }
  .pointer {
    stroke: var(--text);
    stroke-width: 2;
    stroke-linecap: round;
  }
  .label {
    font-size: 9px;
    color: var(--muted);
    white-space: nowrap;
    letter-spacing: 0.02em;
  }
</style>
