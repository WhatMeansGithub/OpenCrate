<script lang="ts">
  // A deck's mixer channel: the gain knob, the level meter next to the volume
  // fader, and the peak in dB. With one deck the knob and number sit beside
  // the fader. In the mixer between two or four decks the channel also has
  // the EQ and the headphone cue button: knobs in one column, peak, meter and
  // fader beside them.
  import { GAIN_RANGE_DB, currentModel, decks, letter, setGain, setPfl, setVolume, view } from "./playback.svelte";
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
    /** The right-hand channel of two: everything the other way round. */
    mirrored?: boolean;
    /** One of four decks: no taller than the deck beside it, knobs in one
     * column and everything else beside them. */
    compact?: boolean;
  }
  let { deck, mixing = false, mirrored = false, compact = false }: Props = $props();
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

{#snippet head()}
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
{/snippet}

{#if mixing && compact}
  <div class="compact" class:mirrored class:many={(currentModel()?.bands.length ?? 0) > 3} data-deck={deck} use:deckDrop={deck} role="group" aria-label="Deck {letter(deck)} channel">
    <div class="knobs">
      {@render gain()}
      <DeckEq {deck} vertical />
    </div>
    <div class="fader">
      {@render head()}
      {#if view.meterDb}<PeakReadout {deck} />{/if}
      {@render levelsAndFader()}
    </div>
  </div>
{:else if mixing}
  <div class="channel" class:mirrored data-deck={deck} use:deckDrop={deck} role="group" aria-label="Deck {letter(deck)} channel">
    <div class="head">
      {@render head()}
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
    display: grid;
    grid-template-columns: 30px 28px;
    grid-template-rows: auto 1fr;
    column-gap: 2px;
    row-gap: 2px;
    border-radius: 3px;
  }
  .channel:global(.drop-hover) {
    outline: 2px dashed var(--accent);
  }
  .channel.mirrored {
    grid-template-columns: 28px 30px;
  }
  .channel.mirrored .head {
    flex-direction: row-reverse;
  }
  .channel.mirrored .knobs {
    grid-area: 2 / 2;
  }
  .channel.mirrored .fader {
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
    background: var(--deck);
    color: var(--deck-text);
    border-radius: 4px;
    padding: 0 3px;
    font-weight: 700;
    font-size: 11px;
  }
  .knobs {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
  }
  /* The EQ spreads over the height there is, as on a mixer. */
  .knobs :global(.eq.vertical) {
    flex: 1;
    justify-content: space-evenly;
  }
  .fader {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    align-self: stretch;
    min-height: 0;
  }
  .fader :global(.peak) {
    width: 28px;
  }
  .fader .levels {
    flex: 1;
    align-self: stretch;
    min-height: 52px;
    gap: 4px;
  }
  /* A slimmer fader than beside one deck, without its caption. */
  .fader :global(.column),
  .fader :global(.column .fader) {
    width: 16px;
  }
  .fader :global(.column .label) {
    display: none;
  }
  @media (max-width: 1100px) {
    .channel {
      grid-template-columns: 28px 22px;
      column-gap: 1px;
    }
    .channel.mirrored {
      grid-template-columns: 22px 28px;
    }
    .fader :global(.peak) {
      width: 22px;
    }
    .fader .levels {
      gap: 2px;
    }
    .fader :global(.column),
    .fader :global(.column .fader) {
      width: 13px;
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
  /* Four decks: knobs | letter, headphone cue, peak, meter and fader. Both
     columns fit the height of the deck beside it. */
  .compact {
    display: flex;
    gap: 3px;
    height: var(--block-h);
    min-height: 0;
  }
  .compact.mirrored {
    flex-direction: row-reverse;
  }
  .compact .knobs {
    justify-content: space-between;
    width: 30px;
    min-height: 0;
  }
  .compact .fader {
    width: 26px;
    gap: 3px;
  }
  .compact .fader .levels {
    min-height: 0;
    gap: 3px;
  }
  .compact .letter {
    min-width: 18px;
    text-align: center;
    line-height: 16px;
  }
  .compact .fader :global(.column),
  .compact .fader :global(.column .fader) {
    width: 13px;
  }
  .compact .fader :global(.peak) {
    width: 26px;
  }
  .compact .knobs :global(.eq .kill) {
    height: 21px;
  }
  /* Four bands in a small window: the knobs' captions give way (each knob
     still says what it is on hover). */
  @media (max-height: 760px) {
    .compact.many .knobs :global(.knob .label) {
      display: none;
    }
  }
</style>
