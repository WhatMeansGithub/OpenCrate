<script lang="ts">
  // Loop buttons in the deck's control row: IN / OUT set a loop by hand,
  // RELOOP / EXIT leaves it or goes back into it, and the auto loop button
  // loops that many beats (½ / ×2 halve or double the loop, or pick the
  // size when there's none).
  import { autoLoop, beatsLabel, decks, loopBeatsOf, loopIn, loopOut, reloopExit, resizeLoop } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);
  // The loop's length in beats (shown on the auto loop button while looping).
  const size = $derived(d.loop ? (loopBeatsOf(deck, d.loop) ?? null) : null);
  const shown = $derived(d.looping && size !== null ? size : d.loopBeats);
  const autoOn = $derived(d.looping && size === d.loopBeats);
</script>

<div class="loops" role="group" aria-label="Loops">
  <button
    class:armed={d.loopInMs !== null}
    disabled={!d.loaded}
    onclick={() => loopIn(deck)}
    title="LOOP IN: the loop starts here (on the beat with quantize)"
  >
    IN
  </button>
  <button
    disabled={!d.loaded || (d.loopInMs === null && !d.looping)}
    onclick={() => loopOut(deck)}
    title="LOOP OUT: loop from IN to here (while looping: end the loop here)"
  >
    OUT
  </button>
  <button
    class="reloop"
    class:on={d.looping}
    disabled={!d.loaded || !d.loop}
    onclick={() => reloopExit(deck)}
    title={d.looping ? "EXIT: leave the loop and play on" : "RELOOP: back to the loop's start and loop again"}
  >
    {d.looping ? "EXIT" : "RELOOP"}
  </button>
  <button disabled={!d.loaded} onclick={() => resizeLoop(deck, 0.5)} title="Halve the loop (or a smaller auto loop)">½</button>
  <button
    class="auto"
    class:on={autoOn}
    disabled={!d.loaded}
    onclick={() => autoLoop(deck, d.loopBeats)}
    title="Auto loop: loop {beatsLabel(d.loopBeats)} beat{d.loopBeats > 1 ? 's' : ''} from here (press again to leave it)"
  >
    {beatsLabel(shown)}
  </button>
  <button disabled={!d.loaded} onclick={() => resizeLoop(deck, 2)} title="Double the loop (or a bigger auto loop)">×2</button>
</div>

<style>
  .loops {
    display: flex;
    gap: 2px;
    flex: none;
  }
  /* Player buttons: flat, small corners, a little depth (see Player). */
  button {
    font: inherit;
    border-radius: var(--pb-radius);
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    height: 28px;
    padding: 0 7px;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.03em;
    flex: none;
    color: #3ddc84;
  }
  button:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .reloop {
    min-width: 58px;
  }
  .auto {
    min-width: 34px;
    font-variant-numeric: tabular-nums;
  }
  .armed {
    border-color: #3ddc84;
  }
  .on {
    background: #3ddc84;
    border-color: #3ddc84;
    color: #000;
  }
</style>
