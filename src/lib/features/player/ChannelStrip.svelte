<script lang="ts">
  // A deck's mixer channel: the gain knob, the level meter next to the volume
  // fader, and the peak in dB. With two decks they're stacked; with one deck
  // there's width to spare, so the knob and number sit beside the fader and
  // it gets the full height.
  import { GAIN_RANGE_DB, decks, setGain, setVolume, view } from "./playback.svelte";
  import PeakReadout from "./PeakReadout.svelte";
  import Knob from "./Knob.svelte";
  import VolumeFader from "./VolumeFader.svelte";
  import VuMeter from "./VuMeter.svelte";

  interface Props {
    deck: number;
    /** Two decks: a shorter fader, and the meters side by side in the middle. */
    mixing?: boolean;
  }
  let { deck, mixing = false }: Props = $props();
  const d = $derived(decks[deck]);
  const db = $derived(d.gain * GAIN_RANGE_DB);
</script>

<div class="strip" class:two={mixing} role="group" aria-label="Deck {String.fromCharCode(65 + deck)} channel">
  <div class="top">
    {#if view.meterDb && !mixing}<PeakReadout {deck} />{/if}
    <Knob
      value={d.gain}
      label="GAIN"
      title="Gain: {db > 0 ? '+' : ''}{db.toFixed(1)} dB. Turn it so both decks' meters match. Double-click to reset."
      onchange={(v) => setGain(deck, v)}
    />
  </div>
  <!-- Two decks: the number right above the meter. -->
  {#if view.meterDb && mixing}<PeakReadout {deck} />{/if}
  <div class="levels" class:mirrored={mixing && deck === 0}>
    <VuMeter {deck} />
    <VolumeFader value={d.volume} short={mixing} disabled={view.externalMixer} onchange={(v) => setVolume(deck, v)} />
  </div>
</div>

<style>
  /* One deck: knob and number beside the meter and fader. */
  .strip {
    flex: none;
    display: flex;
    gap: 6px;
  }
  .top {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    width: 36px;
  }
  /* No height of its own: the meter and fader fill what's left. */
  .levels {
    min-height: 48px;
    display: flex;
    gap: 6px;
  }
  .strip.two {
    flex-direction: column;
    align-items: center;
    gap: 4px;
    width: 36px;
  }
  /* Two decks: each meter against the middle divider (deck A's strip is
     left of it, so its meter goes on the right). */
  .two .levels {
    flex: 1;
    align-self: stretch;
  }
  .levels.mirrored {
    flex-direction: row-reverse;
  }
</style>
