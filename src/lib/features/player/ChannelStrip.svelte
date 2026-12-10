<script lang="ts">
  // A deck's mixer channel: the gain knob, and below it the level meter next
  // to the volume fader. It takes the height the rest of the deck has.
  import { GAIN_RANGE_DB, decks, setGain, setVolume } from "./playback.svelte";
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

<div class="strip" role="group" aria-label="Deck {String.fromCharCode(65 + deck)} channel">
  <Knob
    value={d.gain}
    label="GAIN"
    title="Gain: {db > 0 ? '+' : ''}{db.toFixed(1)} dB. Turn it so both decks' meters match. Double-click to reset."
    onchange={(v) => setGain(deck, v)}
  />
  <div class="levels" class:mirrored={mixing && deck === 0} class:two={mixing}>
    <VuMeter {deck} />
    <VolumeFader value={d.volume} short={mixing} onchange={(v) => setVolume(deck, v)} />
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
    align-self: stretch;
    justify-content: center;
    gap: 6px;
  }
  /* Two decks: each meter against the middle divider (deck A's strip is
     left of it, so its meter goes on the right). */
  .levels.two {
    justify-content: flex-start;
  }
  .levels.mirrored {
    flex-direction: row-reverse;
  }
</style>
