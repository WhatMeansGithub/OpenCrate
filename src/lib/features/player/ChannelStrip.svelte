<script lang="ts">
  // A deck's mixer channel: the gain knob, and below it the level meter next
  // to the volume fader. It takes the height the rest of the deck has.
  import { GAIN_RANGE_DB, decks, setGain, setVolume } from "./playback.svelte";
  import Knob from "./Knob.svelte";
  import VolumeFader from "./VolumeFader.svelte";
  import VuMeter from "./VuMeter.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);
  const db = $derived(d.gain * GAIN_RANGE_DB);
</script>

<div class="strip" role="group" aria-label="Deck {String.fromCharCode(65 + deck)} channel">
  <Knob
    value={d.gain}
    label="GAIN"
    title="Gain: {db > 0 ? '+' : ''}{db.toFixed(1)} dB. Turn it so both decks' meters match. Double-click to reset."
    onchange={(v) => setGain(deck, v)}
  />
  <div class="levels">
    <VuMeter {deck} />
    <VolumeFader value={d.volume} onchange={(v) => setVolume(deck, v)} />
  </div>
</div>

<style>
  .strip {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    width: 36px;
  }
  /* No height of its own: the meter and fader fill what's left. */
  .levels {
    flex: 1;
    min-height: 48px;
    display: flex;
    justify-content: center;
    gap: 6px;
  }
</style>
