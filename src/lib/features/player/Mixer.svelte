<script lang="ts">
  // The mixer between the decks: one channel per deck (left to right as the
  // decks around it: C A, then B D), the headphone knobs and the crossfader.
  import ChannelStrip from "./ChannelStrip.svelte";
  import MixerBar from "./MixerBar.svelte";

  interface Props {
    channels: number[];
  }
  let { channels }: Props = $props();
</script>

<div class="mixer" class:two={channels.length === 2} role="group" aria-label="Mixer">
  <div class="channels">
    {#each channels as deck, i (deck)}
      {#if i === channels.length / 2}<span class="divider"></span>{/if}
      <!-- Two channels face each other: faders inside, knobs outside. -->
      <ChannelStrip {deck} mixing mirrored={channels.length === 2 && i === 1} />
    {/each}
  </div>
  <MixerBar crossfader stacked />
</div>

<style>
  .mixer {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 0 8px;
    border-left: 1px solid var(--border);
    border-right: 1px solid var(--border);
  }
  /* Room for a crossfader you can use. */
  .mixer.two {
    min-width: 190px;
  }
  .channels {
    flex: 1;
    display: flex;
    justify-content: center;
    gap: 8px;
  }
  .two .channels {
    gap: 14px;
  }
  .divider {
    width: 1px;
    background: var(--border);
  }
  @media (max-width: 1100px) {
    .mixer {
      padding: 0 4px;
    }
    .channels {
      gap: 4px;
    }
  }
</style>
