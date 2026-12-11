<script lang="ts">
  // A deck's controls: hot cues (click an empty one to set it, right-click
  // to change it), track info, the overview (click to jump), transport with
  // memory cues and quantize, and the mixing or grid tools. With one deck
  // also its EQ and channel strip (with two they're in the mixer between the
  // decks). The deck left of the mixer is mirrored, so CUE and play sit next
  // to it. Four decks use DeckBlock instead.
  import {
    callMemory,
    cueDown,
    cueUp,
    decks,
    letter,
    load,
    memoryHere,
    setPfl,
    setQuantize,
    soundingKey,
    toggleMemoryCue,
    togglePlay,
    view,
  } from "./playback.svelte";
  import { ui } from "$lib/ui.svelte";
  import { deckWidgets } from "$lib/deckWidgets";
  import DeckGrid from "./DeckGrid.svelte";
  import DeckOverview from "./DeckOverview.svelte";
  import DeckTime from "./DeckTime.svelte";
  import HotCues from "./HotCues.svelte";
  import EditedTag from "./EditedTag.svelte";
  import { deckDrop } from "./drop";
  import { formatKey } from "./keys";
  import { displayKey } from "$lib/keyNotation";
  import DeckEq from "./DeckEq.svelte";
  import Cover from "./Cover.svelte";
  import DeckMix from "./DeckMix.svelte";
  import DeckLoops from "./DeckLoops.svelte";
  import DeckCues from "./DeckCues.svelte";
  import ChannelStrip from "./ChannelStrip.svelte";
  import DeckPages from "./DeckPages.svelte";

  interface Props {
    deck: number;
    /** Show "Load selected" (two decks). */
    loadButton?: boolean;
    /** Two decks: sync, master and key sync; the mixer has the EQ. */
    mixing?: boolean;
    /** Left of the mixer: controls right to left. */
    mirrored?: boolean;
  }
  let { deck, loadButton = false, mixing = false, mirrored = false }: Props = $props();
  // Beside the mixer there are two sizes: "full" (a wide window: two rows
  // of tools) and narrow (one page of tools at a time, in two rows).
  let width = $state(0);
  const full = $derived(width >= 505);
  let page = $state<"tempo" | "cues">("tempo");
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);
  const bpm = $derived(track?.bpm ? track.bpm * d.tempo : null);
  const onMemory = $derived((d.positionMs, d.editRev, memoryHere(deck)));
  const cueCount = $derived(track ? track.cues.length + track.loops.length : 0);

  const key = $derived(soundingKey(deck));

</script>

{#snippet transport()}
  <button
    class="cue"
    onpointerdown={() => cueDown(deck)}
    onpointerup={() => cueUp(deck)}
    onpointerleave={() => cueUp(deck)}
    disabled={!d.loaded}
    title="CUE: while playing, back to the cue point. At the cue point, hold to play."
  >
    CUE
  </button>
  <button
    class="play"
    class:on={d.playing}
    onpointerdown={(e) => e.button === 0 && togglePlay(deck)}
    onclick={(e) => e.detail === 0 && togglePlay(deck)} disabled={!d.loaded} title="Play / pause" aria-label={d.playing ? "Pause" : "Play"}>
    {d.playing ? "❚❚" : "▶"}
  </button>
{/snippet}

{#snippet cueTools()}
  <div class="memory" role="group" aria-label="Memory cues">
    <button onclick={() => callMemory(deck, -1)} disabled={!d.loaded} title="Previous memory cue" aria-label="Previous memory cue">◁</button>
    <button
      class="mem"
      class:del={onMemory}
      onclick={() => toggleMemoryCue(deck)}
      disabled={!d.loaded}
      title={onMemory ? "Delete this memory cue" : "Store a memory cue here (the cue point when stopped)"}
    >
      {onMemory ? "DELETE" : "MEMORY"}
    </button>
    <button onclick={() => callMemory(deck, 1)} disabled={!d.loaded} title="Next memory cue" aria-label="Next memory cue">▷</button>
  </div>
  <DeckLoops {deck} />
  <button
    class="tog"
    class:on={view.quantize}
    onclick={() => setQuantize(!view.quantize)}
    title="Quantize: new cues snap to the nearest beat, and hot cue jumps keep the beat"
  >
    Q
  </button>
  <button
    class="tog"
    class:on={d.gridEdit}
    disabled={!d.loaded}
    onclick={() => (d.gridEdit = !d.gridEdit)}
    title="Edit the beatgrid: move it, set the downbeat, change the tempo"
  >
    GRID
  </button>
  <button
    class="tog"
    class:on={d.cueList}
    disabled={!d.loaded}
    onclick={() => (d.cueList = !d.cueList)}
    title="The track's cues and saved loops: go to one, name it, change its colour, delete it"
  >
    CUES{#if cueCount}<span class="count">{cueCount}</span>{/if}
  </button>
{/snippet}

<div class="panel" class:mixing class:full={mixing && full} class:narrow={mixing && !full} class:mirrored data-deck={deck} use:deckDrop={deck}>
  <div class="body">
    <div class="main" bind:clientWidth={width}>
      <HotCues {deck} />
      <div class="info">
        <div class="badge" class:art={!!(track && ui.showArtwork && d.artUrl)}>
          <span class="letter">{letter(deck)}</span>
          {#if track && ui.showArtwork}<Cover url={d.artUrl} size={mixing && !full ? 32 : 22} />{/if}
        </div>
        <div class="title">
          {#if d.loading}
            <span class="muted">Loading…</span>
          {:else if d.error}
            <span class="err" title={d.error}>{d.error}</span>
          {:else if track}
            <b title={track.location}>{track.title}</b>
            <span class="muted">{track.artist}</span>
          {:else}
            <span class="muted">Drag a track here, double-click it, or right-click → Load</span>
          {/if}
        </div>
        <div class="stats">
          {#if track}
            <span class="stat" title={track.bpm ? `Track: ${track.bpm.toFixed(2)} BPM` : "No tempo"}>
              <b class:changed={d.tempo !== 1}>{bpm ? bpm.toFixed(1) : "–"}</b> <span class="muted unit">BPM</span>
            </span>
            {#if key}<span class="stat" class:changed={d.keyShift !== 0 || (!d.keylock && d.tempo !== 1)} title="Key (as it sounds now)">{displayKey(formatKey(key), ui.keyNotation)}</span>{/if}
            <EditedTag {deck} short={mixing && width < 290} />
          {/if}
          <DeckTime {deck} />
        </div>
        {#if loadButton}
          <button
            class="load"
            disabled={ui.selectedTrackId === null || d.playing}
            onclick={() => ui.selectedTrackId !== null && load(deck, ui.selectedTrackId)}
            title={d.playing ? "Stop this deck to load another track" : "Load the track selected in the list into this deck"}
          >
            <!-- Narrow decks: just "Load", so the title keeps some room. -->
            Load<span class="wide">&nbsp;selected</span>
          </button>
        {/if}
      </div>

      <!-- Controls other features put on a deck (e.g. DVS). -->
      {#each deckWidgets as Widget, i (i)}<Widget {deck} />{/each}

      <DeckOverview {deck} />

      {#if !mixing}
        <div class="controls">
          {@render transport()}
          {@render cueTools()}
            {#if view.headphones}
              <button
                class="tog"
                class:on={d.pfl}
                onclick={() => setPfl(deck, !d.pfl)}
                aria-pressed={d.pfl}
                title="Headphone cue: hear this deck in the headphones, whatever its fader and the crossfader do"
                aria-label="Headphone cue"
              >
                <svg viewBox="0 0 14 14" width="13" height="13" aria-hidden="true">
                  <path d="M2.5 9 V7 a4.5 4.5 0 0 1 9 0 V9" fill="none" stroke="currentColor" stroke-width="1.4" />
                  <rect x="1.5" y="8" width="3" height="4.5" rx="1" fill="currentColor" />
                  <rect x="9.5" y="8" width="3" height="4.5" rx="1" fill="currentColor" />
                </svg>
              </button>
            {/if}
          <!-- One deck: the tempo tools share this row. -->
          {#if !d.gridEdit}<DeckMix {deck} inline />{/if}
          <div class="eqslot"><DeckEq {deck} /></div>
        </div>
        {#if d.gridEdit}<DeckGrid {deck} />{/if}
      {:else if full}
        <div class="controls">
          {@render transport()}
          {@render cueTools()}
        </div>
        {#if d.gridEdit}
          <DeckGrid {deck} />
        {:else}
          <DeckMix {deck} {mixing} />
        {/if}
      {:else}
        <div class="controls">
          {@render transport()}
          <DeckMix {deck} {mixing} part="sync" />
        </div>
        {#if d.gridEdit}
          <DeckGrid {deck} />
        {:else}
          <!-- The page switch stands beside what it switches, on the outer
               side. Both pages sit in one place, so the height never moves. -->
          <div class="paged">
            <div class="pager">
              <div class="page" class:off={page !== "tempo"}><DeckMix {deck} {mixing} part="tempo" /></div>
              <div class="page controls tools" class:off={page !== "cues"}>{@render cueTools()}</div>
            </div>
            <DeckPages bind:page />
          </div>
        {/if}
      {/if}
    </div>
    {#if !mixing}<ChannelStrip {deck} />{/if}
  </div>
  <!-- Between the mixer and the edge the list covers the deck, so the player
       doesn't grow. -->
  {#if d.cueList && d.loaded}<div class="cuelist"><DeckCues {deck} /></div>{/if}
</div>

<style>
  .panel:global(.drop-hover) {
    outline: 2px dashed var(--accent);
    outline-offset: 3px;
    border-radius: 3px;
  }
  .panel {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    font-size: 13px;
  }
  .body {
    display: flex;
    gap: 10px;
  }
  .main {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    container-type: inline-size;
  }
  .memory {
    display: flex;
    gap: 2px;
  }
  .memory button,
  .tog {
    height: 28px;
    padding: 0 7px;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.03em;
    flex: none;
  }
  .mem {
    min-width: 62px;
    color: #ff6b6b;
  }
  .mem.del {
    background: #ff5050;
    border-color: #ff5050;
    color: #fff;
  }
  .count {
    margin-left: 4px;
    font-weight: 500;
    opacity: 0.75;
  }
  .tog.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
  .info {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    height: 22px;
  }
  .letter {
    flex: none;
    background: var(--deck);
    color: var(--deck-text);
    border-radius: 4px;
    padding: 0 6px;
    font-weight: 700;
    font-size: 11px;
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .title b {
    margin-right: 6px;
  }
  .stat {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    min-width: 0;
  }
  /* Player buttons: flat, small corners, a little depth (see Player). */
  button {
    font: inherit;
    border-radius: var(--pb-radius);
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
  }
  button:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .cue,
  .play {
    width: 50px;
    height: 32px;
    font-weight: 700;
    flex: none;
  }
  .cue {
    color: #ffb454;
    border-color: #ffb454;
  }
  .play {
    color: var(--ok);
    border-color: var(--ok);
    font-size: 14px;
  }
  .play.on {
    background: var(--ok-bg);
  }
  .changed {
    color: var(--accent);
  }
  .eqslot {
    margin-left: auto;
  }
  .load {
    box-shadow: none;
    flex: none;
    font-size: 12px;
    padding: 2px 10px;
    background: none;
  }
  .badge,
  .stats {
    display: contents;
  }

  /* ---- Beside the mixer (two or four decks): every row full width. */
  .mixing,
  .mixing .main,
  .mixing .body {
    height: 100%;
  }
  .mixing {
    position: relative;
  }
  .mixing .body {
    flex: 1;
    min-height: 0;
  }
  .mixing .main {
    gap: 5px;
    justify-content: space-between;
  }
  .mixing :global(.hc) {
    height: 17px;
    line-height: 15px;
  }
  .mixing :global(.overview-box) {
    flex: 1 0 22px;
    max-height: 40px;
  }
  .mixing .controls {
    flex-wrap: nowrap;
    gap: 6px;
  }
  .mixing .cue,
  .mixing .play {
    width: 52px;
    height: 36px;
  }
  .mixing .info {
    gap: 8px;
  }
  .mixing .title b {
    margin-right: 6px;
  }
  .mixing .cuelist {
    position: absolute;
    inset: 22px 0 0;
    overflow-y: auto;
    background: var(--panel);
    z-index: 4;
  }
  .cuelist {
    display: contents;
  }
  .mixing .cuelist {
    display: block;
  }

  /* Two decks, wide: the cue tools share CUE and play's row. */
  .full .controls {
    gap: 4px;
  }
  .full .controls :global(.loops) {
    flex: 1;
  }
  .full .controls :global(.loops button) {
    flex: 1 0 auto;
    min-width: 0;
    height: 30px;
    padding: 0 3px;
  }
  .full .controls :global(.loops .reloop) {
    min-width: 46px;
  }
  .full .memory button,
  .full .tog {
    height: 30px;
  }
  .full .controls button {
    flex-shrink: 0;
  }
  .full .cue,
  .full .play {
    width: 46px;
  }
  .full .memory button,
  .full .tog {
    padding: 0 4px;
  }
  .full .mem {
    min-width: 54px;
  }

  /* Narrow: the title and the numbers on two lines beside the cover. */
  .narrow .info {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    grid-template-areas:
      "badge title load"
      "badge stats stats";
    column-gap: 6px;
    row-gap: 1px;
    height: 34px;
  }
  .narrow .badge {
    grid-area: badge;
    position: relative;
    display: flex;
    align-items: stretch;
    align-self: stretch;
  }
  .narrow .badge .letter {
    display: flex;
    align-items: center;
    padding: 0 4px;
  }
  /* With a cover, the letter sits in its corner. */
  .narrow .badge.art {
    align-items: center;
  }
  .narrow .badge.art .letter {
    position: absolute;
    left: -2px;
    top: -2px;
    z-index: 1;
    font-size: 9px;
    padding: 0 3px;
    pointer-events: none;
  }
  .narrow .title {
    grid-area: title;
    line-height: 16px;
  }
  .narrow .load {
    grid-area: load;
    padding: 0 6px;
    height: 16px;
    font-size: 10px;
  }
  .narrow .wide {
    display: none;
  }
  .narrow .stats {
    grid-area: stats;
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    height: 17px;
    white-space: nowrap;
  }
  .narrow .stats :global(.time) {
    min-width: 0;
    margin-left: auto;
    gap: 5px;
  }
  .narrow .controls:not(.tools) {
    gap: 4px;
  }
  .narrow .controls .cue,
  .narrow .controls .play {
    flex: 1 1 0;
    width: auto;
    min-width: 36px;
  }
  .narrow .controls :global(.mix.split) {
    flex: 1.6 1 auto;
    min-width: 0;
  }
  .narrow .controls :global(.mix.split .tog) {
    flex: 1 1 auto;
    height: 36px;
  }
  .paged {
    display: flex;
    gap: 5px;
    align-items: stretch;
  }
  .pager {
    flex: 1;
    min-width: 0;
    display: grid;
  }
  .page {
    grid-area: 1 / 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .page.off {
    visibility: hidden;
  }
  /* Cues & loops: loops on one row, memory cues and toggles on the other. */
  .narrow .page.tools {
    flex-direction: row;
    flex-wrap: wrap;
    align-content: space-between;
    gap: 3px;
  }
  .narrow .tools :global(.loops) {
    flex: 1 0 100%;
    order: -1;
  }
  .narrow .tools :global(.loops button) {
    flex: 1 1 0;
    min-width: 0;
    height: 25px;
    padding: 0;
  }
  .narrow .tools :global(.loops .reloop) {
    flex-grow: 2;
  }
  .narrow .tools .memory {
    flex: 2 1 0;
  }
  .narrow .tools .memory button {
    flex: 1 1 auto;
    min-width: 0;
    height: 25px;
    padding: 0 4px;
  }
  .narrow .tools .tog {
    flex: 1 0 auto;
    height: 25px;
    padding: 0 5px;
  }
  /* Narrow beatgrid tools: two rows, like the pages they replace. */
  .narrow :global(.grid) {
    gap: 3px 4px;
  }
  .narrow :global(.grid .label),
  .narrow :global(.grid .muted) {
    display: none;
  }

  .narrow :global(.hcname) {
    display: none;
  }
  /* ---- Left of the mixer: the rows run right to left, towards it. Text and
     the order inside a group of buttons stay as they are. */
  .mirrored .stats,
  .mirrored .controls,
  .mirrored .paged,
  .mirrored.full .info,
  .mirrored :global(.mix),
  .mirrored :global(.grid),
  .mirrored :global(.dvs) {
    flex-direction: row-reverse;
  }
  .mirrored.narrow .info {
    grid-template-columns: auto minmax(0, 1fr) auto;
    grid-template-areas:
      "load title badge"
      "stats stats badge";
  }
  .mirrored .title {
    text-align: right;
  }
  .mirrored .stats :global(.time) {
    justify-content: flex-start;
    margin: 0 auto 0 0;
  }
  .mirrored .page.tools {
    flex-wrap: wrap;
  }
  /* Between two decks: the deck's colour on its outer edge, nothing more. */
  .panel.mixing {
    box-sizing: border-box;
    padding: 0 0 0 6px;
    border-left: 3px solid var(--deck);
  }
  .panel.mixing:not(.mirrored) {
    padding: 0 6px 0 0;
    border-left: none;
    border-right: 3px solid var(--deck);
  }
</style>
