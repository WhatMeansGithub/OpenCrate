<script lang="ts">
  // A deck's EQ, laid out like the chosen mixer's channel: knobs, or kill
  // buttons (Settings → Mixer).
  import { currentModel, decks, setEq, view } from "./playback.svelte";
  import Knob from "./Knob.svelte";

  interface Props {
    deck: number;
    /** A mixer channel: stacked, highs on top, smaller. */
    vertical?: boolean;
  }
  let { deck, vertical = false }: Props = $props();
  const d = $derived(decks[deck]);
  const model = $derived(currentModel());
  // In a row: low to high; stacked: high on top, as the models list them.
  // `i` stays the band's own index, so what the knobs do doesn't change.
  const bands = $derived(model ? model.bands.map((band, i) => ({ band, i })) : []);
  const shown = $derived(vertical ? bands : [...bands].reverse());

  function describe(i: number) {
    const b = model?.bands[i];
    if (!b) return "";
    const cut = b.kill ? "full kill" : `${b.cut_db} dB`;
    return `${b.label}: ${cut} to +${b.boost_db} dB (${model?.name}). Double-click to reset.`;
  }
</script>

{#if model}
  <div class="eq" class:vertical role="group" aria-label="EQ ({model.name})" title={model.name}>
    {#each shown as { band, i } (band.label)}
      {#if view.eqControls === "knobs"}
        <Knob small={vertical} value={d.eq[i]} label={band.label} title={describe(i)} onchange={(v) => setEq(deck, i, v)} />
      {:else}
        <button
          class="kill"
          class:on={d.eq[i] <= -1}
          onclick={() => setEq(deck, i, d.eq[i] <= -1 ? 0 : -1)}
          title="{band.label}: {band.kill ? 'kill' : `cut ${band.cut_db} dB`} ({model.name})"
          aria-pressed={d.eq[i] <= -1}
        >
          {band.label}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .eq {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .eq.vertical {
    flex-direction: column;
    gap: 3px;
  }
  .kill {
    font: inherit;
    font-size: 10px;
    font-weight: 700;
    min-width: 34px;
    height: 26px;
    padding: 0 4px;
    border-radius: var(--pb-radius);
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
    cursor: pointer;
    white-space: nowrap;
  }
  .kill:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  .kill.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
  /* In the mixer: narrow, two-word labels on two lines. */
  .vertical .kill {
    width: 32px;
    min-width: 0;
    height: 31px;
    padding: 0;
    font-size: 9px;
    line-height: 10px;
    white-space: normal;
  }
</style>
