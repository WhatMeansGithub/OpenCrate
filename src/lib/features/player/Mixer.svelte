<script lang="ts">
  // The mixer between two decks: their channels, the headphone knobs and the
  // crossfader. (Four decks lay their channels out in the player's grid.)
  import ChannelStrip from "./ChannelStrip.svelte";
  import MixerBar from "./MixerBar.svelte";

</script>

<div class="mixer" role="group" aria-label="Mixer">
  <div class="channels">
    <!-- The two face each other: faders inside, knobs outside. -->
    <ChannelStrip deck={0} mixing />
    <span class="divider"></span>
    <ChannelStrip deck={1} mixing mirrored />
  </div>
  <MixerBar crossfader stacked />
</div>

<style>
  .mixer {
    display: flex;
    flex-direction: column;
    gap: 4px;
    /* Room for a crossfader you can use. */
    min-width: 190px;
    padding: 0 8px;
    border-left: 1px solid var(--border);
    border-right: 1px solid var(--border);
  }
  .channels {
    flex: 1;
    display: flex;
    justify-content: center;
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
