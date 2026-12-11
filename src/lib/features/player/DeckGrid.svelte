<script lang="ts">
  // Beatgrid tools (shown instead of the mixing row while GRID is on):
  // nudge the grid earlier/later, make the playhead a downbeat, set the
  // tempo. Changes are saved in OpenCrate only.
  import { decks, gridBpmHere, gridDownbeatHere, gridSetBpm, gridShift } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);
  // Re-read after every edit and poll.
  const bpm = $derived((d.editRev, d.positionMs, gridBpmHere(deck)));
  let typed = $state("");

  function applyTyped() {
    const v = parseFloat(typed.replace(",", "."));
    if (Number.isFinite(v)) gridSetBpm(deck, v);
    typed = "";
  }
  const shiftTitle = (ms: number) => `Move the grid ${Math.abs(ms)} ms ${ms < 0 ? "earlier" : "later"}`;
</script>

<div class="grid" role="group" aria-label="Beatgrid tools">
  <span class="label">GRID</span>
  <div class="group">
    <button onclick={() => gridShift(deck, -10)} title={shiftTitle(-10)}>«</button>
    <button onclick={() => gridShift(deck, -1)} title={shiftTitle(-1)}>‹</button>
    <span class="muted small">move</span>
    <button onclick={() => gridShift(deck, 1)} title={shiftTitle(1)}>›</button>
    <button onclick={() => gridShift(deck, 10)} title={shiftTitle(10)}>»</button>
  </div>
  <button class="wide" onclick={() => gridDownbeatHere(deck)} title="Put beat 1 of a bar exactly at the playhead (moves the grid there)">
    Beat 1 here
  </button>
  <div class="group">
    <button onclick={() => bpm && gridSetBpm(deck, Math.round((bpm - 0.01) * 100) / 100)} title="0.01 BPM slower (makes the grid steady)">−</button>
    <input
      class="bpm"
      placeholder={bpm ? bpm.toFixed(2) : "BPM"}
      bind:value={typed}
      onkeydown={(e) => e.key === "Enter" && applyTyped()}
      onblur={() => typed && applyTyped()}
      aria-label="Grid tempo (type and press Enter)"
      title="The grid's tempo here: type a new one and press Enter"
    />
    <button onclick={() => bpm && gridSetBpm(deck, Math.round((bpm + 0.01) * 100) / 100)} title="0.01 BPM faster (makes the grid steady)">+</button>
    <button onclick={() => bpm && gridSetBpm(deck, bpm / 2)} title="Half the tempo">½</button>
    <button onclick={() => bpm && gridSetBpm(deck, bpm * 2)} title="Double the tempo">×2</button>
  </div>
  <button class="done" onclick={() => (d.gridEdit = false)}>Done</button>
</div>

<style>
  .grid {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: 36px;
    font-size: 12px;
  }
  .label {
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.06em;
    color: var(--accent);
  }
  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
  }
  button {
    font: inherit;
    min-width: 24px;
    height: 24px;
    padding: 0 6px;
    border-radius: var(--pb-radius);
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
    cursor: pointer;
  }
  button:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  .wide {
    padding: 0 10px;
  }
  .done {
    margin-left: auto;
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
  .bpm {
    width: 64px;
    height: 24px;
    box-sizing: border-box;
    text-align: center;
    font: inherit;
    font-variant-numeric: tabular-nums;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
  }
  .bpm::placeholder {
    color: var(--text);
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 10px;
    padding: 0 3px;
  }
  /* A narrow deck (the container is DeckPanel's .main): three even rows,
     move / beat 1 and done / tempo. */
  @container (width < 340px) {
    .grid {
      gap: 3px;
      min-height: 0;
    }
    .label,
    .small {
      display: none;
    }
    .group {
      flex: 1 1 100%;
      min-width: 0;
      flex-wrap: nowrap;
    }
    .group button {
      flex: 1 1 0;
      min-width: 0;
      padding: 0;
    }
    .group .bpm {
      flex: 2.4 1 0;
      width: auto;
      min-width: 0;
      padding: 0;
    }
    .wide,
    .done {
      flex: 1 0 auto;
      margin-left: 0;
      padding: 0 4px;
    }
  }
</style>
