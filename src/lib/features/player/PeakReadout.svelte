<script lang="ts">
  // A deck's highest recent peak in dB below full scale. Updates outside
  // Svelte's rendering, like the meter.
  import { onDestroy, onMount } from "svelte";
  import { CLIP_LEVEL, FrameGate, levels } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();

  /** How long a peak stays on show, so the number can be read. */
  const HOLD_MS = 1500;

  let text: HTMLSpanElement | undefined = $state();
  let held = 0;
  let heldAt = 0;
  let frame = 0;
  const gate = new FrameGate();
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!gate.due(now) || !text) return;
    const { peak } = levels[deck];
    if (peak >= held || now - heldAt > HOLD_MS) {
      held = peak;
      heldAt = now;
    }
    const db = held > 0.001 ? 20 * Math.log10(held) : null;
    const over = held > CLIP_LEVEL;
    const shown = db === null ? "–" : `${over ? "+" : ""}${(Math.abs(db) < 0.05 ? 0 : db).toFixed(1)}`;
    if (text.textContent !== shown) {
      text.textContent = shown;
      text.classList.toggle("over", over);
    }
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));
</script>

<span class="peak" bind:this={text} title="Peak level in dB (0 = full scale), after gain and EQ">–</span>

<style>
  .peak {
    flex: none;
    width: 34px;
    font-size: 9px;
    line-height: 11px;
    text-align: center;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .peak:global(.over) {
    color: var(--danger);
  }
</style>
