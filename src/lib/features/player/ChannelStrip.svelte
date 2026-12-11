<script lang="ts">
  // A deck's mixer channel: the gain knob, the level meter next to the volume
  // fader, and the peak in dB. With one deck the knob and number sit beside
  // the fader. In the mixer between two or four decks the channel also has
  // the EQ and the headphone cue button.
  import { GAIN_RANGE_DB, decks, letter, setGain, setPfl, setVolume, view } from "./playback.svelte";
  import PeakReadout from "./PeakReadout.svelte";
  import Knob from "./Knob.svelte";
  import VolumeFader from "./VolumeFader.svelte";
  import VuMeter from "./VuMeter.svelte";
  import DeckEq from "./DeckEq.svelte";
  import { deckDrop } from "./drop";

  interface Props {
    deck: number;
    /** A channel of the mixer between the decks. */
    mixing?: boolean;
    /** Mixer channels with room: knobs beside the fader, not above it. */
    wide?: boolean;
    /** The right-hand channel of two: everything the other way round. */
    mirrored?: boolean;
  }
  let { deck, mixing = false, wide = false, mirrored = false }: Props = $props();
  const d = $derived(decks[deck]);
  const db = $derived(d.gain * GAIN_RANGE_DB);
  // Left of the middle: the meter goes towards the middle.
  const leftSide = $derived(deck % 2 === 0);
</script>

{#snippet gain()}
  <Knob
    small={mixing}
    value={d.gain}
    label="GAIN"
    title="Gain: {db > 0 ? '+' : ''}{db.toFixed(1)} dB. Turn it so the decks' meters match. Double-click to reset."
    onchange={(v) => setGain(deck, v)}
  />
{/snippet}

{#snippet levelsAndFader()}
  <div class="levels" class:mirrored={mixing && leftSide}>
    <VuMeter {deck} />
    <VolumeFader value={d.volume} disabled={view.externalMixer} onchange={(v) => setVolume(deck, v)} />
  </div>
{/snippet}

{#if mixing}
  <div class="channel" class:wide class:mirrored use:deckDrop={deck} role="group" aria-label="Deck {letter(deck)} channel">
    <div class="head">
      <span class="letter">{letter(deck)}</span>
      {#if view.headphones}
        <button
          class="pfl"
          class:on={d.pfl}
          onclick={() => setPfl(deck, !d.pfl)}
          aria-pressed={d.pfl}
          title="Headphone cue: hear deck {letter(deck)} in the headphones, whatever its fader and the crossfader do"
          aria-label="Headphone cue deck {letter(deck)}"
        >
          <svg viewBox="0 0 14 14" width="11" height="11" aria-hidden="true">
            <path d="M2.5 9 V7 a4.5 4.5 0 0 1 9 0 V9" fill="none" stroke="currentColor" stroke-width="1.4" />
            <rect x="1.5" y="8" width="3" height="4.5" rx="1" fill="currentColor" />
            <rect x="9.5" y="8" width="3" height="4.5" rx="1" fill="currentColor" />
          </svg>
        </button>
      {/if}
    </div>
    <div class="knobs">
      {@render gain()}
      <DeckEq {deck} vertical />
    </div>
    <div class="fader">
      {#if view.meterDb}<PeakReadout {deck} />{/if}
      {@render levelsAndFader()}
    </div>
  </div>
{:else}
  <div class="strip" role="group" aria-label="Deck {letter(deck)} channel">
    <div class="top">
      {#if view.meterDb}<PeakReadout {deck} />{/if}
      {@render gain()}
    </div>
    {@render levelsAndFader()}
  </div>
{/if}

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
    justify-content: center;
    gap: 5px;
  }
  .levels.mirrored {
    flex-direction: row-reverse;
  }

  .channel {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    width: 36px;
    border-radius: 3px;
  }
  .channel:global(.drop-hover) {
    outline: 2px dashed var(--accent);
  }
  .channel.wide {
    display: grid;
    grid-template-columns: 34px 34px;
    grid-template-rows: auto 1fr;
    column-gap: 2px;
    width: auto;
  }
  .channel.mirrored .head {
    flex-direction: row-reverse;
  }
  .channel.wide.mirrored .knobs {
    grid-area: 2 / 2;
  }
  .channel.wide.mirrored .fader {
    grid-area: 2 / 1;
  }
  .head {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    height: 18px;
  }
  .letter {
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 4px;
    padding: 0 3px;
    font-weight: 700;
    font-size: 11px;
  }
  .knobs {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
  }
  .fader {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    align-self: stretch;
  }
  .fader .levels {
    flex: 1;
    align-self: stretch;
    min-height: 58px;
  }
  @media (max-height: 760px) {
    .fader .levels {
      min-height: 42px;
    }
  }
  /* A player button (see Player). */
  .pfl {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 17px;
    height: 18px;
    padding: 0;
    border-radius: var(--pb-radius);
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
    cursor: pointer;
  }
  .pfl.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
</style>
