<script lang="ts">
  // The crossfader (two or four decks, in the mixer between them) and the
  // headphone knobs (with one deck, under it). A
  // hardware mixer has its own, and without a headphone output there are no
  // knobs, so there may be nothing to show.
  import { setCueMix, setHeadphoneVolume, view } from "./playback.svelte";
  import Crossfader from "./Crossfader.svelte";
  import Knob from "./Knob.svelte";

  interface Props {
    /** Two or four decks: show the crossfader. */
    crossfader?: boolean;
    /** In the mixer: smaller knobs, tight around the crossfader. */
    stacked?: boolean;
  }
  let { crossfader = false, stacked = false }: Props = $props();
  const fader = $derived(crossfader && !view.externalMixer);
  const percent = (v: number) => `${Math.round(v * 100)} %`;
</script>

{#snippet phones()}
  <Knob
    small={stacked}
    value={view.headphoneVolume * 2 - 1}
    label="PHONES"
    title="Headphone volume: {percent(view.headphoneVolume)}"
    onchange={(v) => setHeadphoneVolume((v + 1) / 2)}
  />
{/snippet}

{#if fader || view.headphones}
  <div class="bar" class:stacked>
    <div class="side">
      {#if view.headphones}
        <!-- The knobs run -1..1; mix and volume 0..1. -->
        <Knob
          small={stacked}
          value={view.cueMix * 2 - 1}
          label="CUE·MIX"
          title="Headphones: cued decks (left) to the mix (right). Now {percent(view.cueMix)} mix."
          onchange={(v) => setCueMix((v + 1) / 2)}
        />
        {#if !stacked}{@render phones()}{/if}
      {/if}
    </div>
    {#if fader}<Crossfader />{/if}
    <div class="side">
      {#if stacked && view.headphones}{@render phones()}{/if}
    </div>
  </div>
{/if}

<style>
  /* Equal sides keep the crossfader in the middle. */
  .bar {
    display: grid;
    grid-template-columns: 1fr minmax(0, 220px) 1fr;
    align-items: center;
    gap: 12px;
  }
  /* In the mixer: one knob each side of the crossfader. */
  .bar.stacked {
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: 2px;
    min-height: 30px;
  }
  .stacked .side :global(.knob) {
    width: 40px;
  }
  .side {
    display: flex;
    gap: 10px;
  }
  /* The knobs' captions are longer than the EQ's. */
  .side :global(.knob) {
    width: 44px;
  }
</style>
