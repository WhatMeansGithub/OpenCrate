<script lang="ts">
  // Elapsed and remaining time, written straight to the page and only when
  // they change.
  import { onDestroy, onMount } from "svelte";
  import { FrameGate, decks, livePosition, view } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);

  let elapsed: HTMLSpanElement | undefined = $state();
  let remaining: HTMLSpanElement | undefined = $state();
  let last = "";
  let frame = 0;
  const gate = new FrameGate();
  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!gate.due(now) || !elapsed || !remaining) return;
    const pos = livePosition(d);
    const duration = d.loaded?.duration_ms ?? 0;
    // Dynamic time: scaled by the tempo fader, so it shows real time.
    const scale = view.timeFormat === "dynamic" && d.tempo > 0 ? 1 / d.tempo : 1;
    const time = `${fmt(pos * scale)}|-${fmt((duration - pos) * scale)}`;
    if (time === last) return;
    last = time;
    elapsed.textContent = fmt(pos * scale);
    remaining.textContent = `-${fmt((duration - pos) * scale)}`;
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));
</script>

<span class="time" title={view.timeFormat === "dynamic" ? "Elapsed / remaining at the current tempo" : "Elapsed / remaining (track time)"}>
  <span class="elapsed" bind:this={elapsed}>0:00.0</span>
  <span class="remaining" bind:this={remaining}>-0:00.0</span>
</span>

<style>
  .time {
    display: flex;
    flex: none;
    gap: 6px;
    font-variant-numeric: tabular-nums;
  }
  .remaining {
    color: var(--muted);
  }
</style>
