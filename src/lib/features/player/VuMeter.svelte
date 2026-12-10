<script lang="ts">
  // A deck's channel meter: segments showing the average level (like a VU
  // meter), a line holding its highest point, and a red light when a peak
  // goes well past full scale. Updates outside Svelte's rendering, like the waveforms.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, levels } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();

  /** Bottom of the scale (dB below full); the top is full scale. */
  const FLOOR = -36;
  /** How fast the bar and the held peak fall, dB per second. */
  const FALL = 26;
  const HOLD_MS = 1000;
  /** Sample peak that lights the red light: +3 dB. Loud masters reach a
   * little over full scale after the EQ with everything flat (an isolator's
   * crossovers move peaks), and the limiter takes care of that much. */
  const CLIP = 10 ** (3 / 20);

  const db = (level: number) => Math.max(FLOOR, level > 0 ? 20 * Math.log10(level) : FLOOR);
  const part = (value: number) => Math.min(1, (value - FLOOR) / -FLOOR);

  let lit: HTMLSpanElement | undefined = $state();
  let hold: HTMLSpanElement | undefined = $state();
  let clip: HTMLSpanElement | undefined = $state();
  let bar = FLOOR;
  let held = FLOOR;
  let heldAt = 0;
  let clippedAt = -Infinity;
  let last = 0;
  let drawn = "";
  let frame = 0;
  const gate = new FrameGate();
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!gate.due(now)) return;
    const fall = (FALL * Math.min(100, now - last)) / 1000;
    last = now;
    const { rms, peak } = levels[deck];
    bar = Math.max(db(rms), bar - fall);
    if (bar >= held) {
      held = bar;
      heldAt = now;
    } else if (now - heldAt > HOLD_MS) held = Math.max(FLOOR, held - fall);
    if (peak > CLIP) clippedAt = now;
    const clipped = now - clippedAt < HOLD_MS;
    const state = `${part(bar).toFixed(3)}|${part(held).toFixed(3)}|${clipped}`;
    if (state === drawn || !lit || !hold || !clip) return;
    drawn = state;
    lit.style.clipPath = `inset(${(1 - part(bar)) * 100}% 0 0 0)`;
    hold.style.bottom = `${part(held) * 100}%`;
    hold.style.visibility = held > FLOOR ? "visible" : "hidden";
    clip.classList.toggle("on", clipped);
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));
</script>

<div class="meter" title="Level after gain and EQ, before the volume fader. Red on top: too loud, turn the gain down.">
  <span class="clip" bind:this={clip}></span>
  <div class="scale">
    <span class="lights off"></span>
    <span class="lights" bind:this={lit} style="clip-path: inset(100% 0 0 0)"></span>
    <span class="hold" bind:this={hold} style="visibility: hidden"></span>
  </div>
</div>

<style>
  .meter {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 8px;
  }
  .clip {
    height: 4px;
    flex: none;
    border-radius: 1px;
    background: #ff3b3b;
    opacity: 0.18;
  }
  .clip:global(.on) {
    opacity: 1;
    box-shadow: 0 0 5px #ff3b3b;
  }
  .scale {
    position: relative;
    flex: 1;
  }
  /* Green up to -9 dB, amber to -3, red above; cut into 3 px segments. */
  .lights {
    position: absolute;
    inset: 0;
    background: linear-gradient(to top, #3ddc84 75%, #ffb454 75% 91.7%, #ff3b3b 91.7%);
    mask-image: repeating-linear-gradient(to top, #000 0 3px, transparent 3px 4px);
  }
  .lights.off {
    opacity: 0.18;
  }
  .hold {
    position: absolute;
    left: 0;
    right: 0;
    height: 2px;
    margin-bottom: -2px;
    background: var(--text);
  }
</style>
