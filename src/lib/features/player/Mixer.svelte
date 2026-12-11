<script lang="ts">
  // The mixer between the decks: one channel per deck (left to right as the
  // decks around it: C A, then B D), the headphone knobs and the crossfader.
  import ChannelStrip from "./ChannelStrip.svelte";
  import MixerBar from "./MixerBar.svelte";

  interface Props {
    channels: number[];
    /** The player has room for knobs beside the faders. */
    wide: boolean;
  }
  let { channels, wide }: Props = $props();
</script>

<div class="mixer" class:two={channels.length === 2} role="group" aria-label="Mixer">
  <div class="channels" class:wide>
    {#each channels as deck, i (deck)}
      {#if i === channels.length / 2}<span class="divider"></span>{/if}
      <!-- Two channels face each other: faders inside, knobs outside. -->
      <ChannelStrip {deck} mixing {wide} mirrored={channels.length === 2 && i === 1} />
    {/each}
  </div>
  <MixerBar crossfader stacked />
</div>

<style>
  .mixer {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 168px;
    padding: 0 8px;
    border-left: 1px solid var(--border);
    border-right: 1px solid var(--border);
  }
  /* Room for a crossfader you can use. */
  .mixer.two {
    min-width: 214px;
  }
  .channels {
    flex: 1;
    display: flex;
    justify-content: center;
    gap: 6px;
  }
  .channels.wide {
    gap: 8px;
  }
  .divider {
    width: 1px;
    background: var(--border);
  }
</style>
