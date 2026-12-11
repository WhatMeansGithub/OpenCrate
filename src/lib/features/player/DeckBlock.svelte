<script lang="ts">
  // One of four decks, all in one place: title line, overview, scrolling
  // waveform, and one row of controls (play, CUE and the pads, whose use the
  // mode switch picks). Sync, tempo and master stand in a slim column on the
  // outer edge; CUE is on the side of the mixer.
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import {
    callMemory,
    cueDown,
    cueUp,
    decks,
    letter,
    load,
    memoryHere,
    phaseOf,
    setMaster,
    setQuantize,
    setTempo,
    setTempoRange,
    soundingKey,
    syncButton,
    toggleMemoryCue,
    togglePlay,
    view,
  } from "./playback.svelte";
  import { ui } from "$lib/ui.svelte";
  import { deckWidgets } from "$lib/deckWidgets";
  import { deckDrop } from "./drop";
  import { formatKey } from "./keys";
  import { displayKey } from "$lib/keyNotation";
  import Cover from "./Cover.svelte";
  import DeckWave from "./DeckWave.svelte";
  import DeckOverview from "./DeckOverview.svelte";
  import DeckTime from "./DeckTime.svelte";
  import HotCues from "./HotCues.svelte";
  import EditedTag from "./EditedTag.svelte";
  import DeckLoops from "./DeckLoops.svelte";
  import DeckMix from "./DeckMix.svelte";
  import DeckGrid from "./DeckGrid.svelte";
  import DeckCues from "./DeckCues.svelte";
  import PitchFader from "./PitchFader.svelte";

  interface Props {
    deck: number;
    /** On the left of the mixer: the controls run towards it. */
    left?: boolean;
  }
  let { deck, left = false }: Props = $props();
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);
  const key = $derived(soundingKey(deck));
  const bpm = $derived(track?.bpm ? track.bpm * d.tempo : null);
  const isMaster = $derived(view.master === deck);
  const following = $derived(d.sync && !isMaster);
  const pct = $derived((d.tempo - 1) * 100);
  const phase = $derived(phaseOf(deck));
  const onMemory = $derived((d.positionMs, d.editRev, memoryHere(deck)));
  const cueCount = $derived(track ? track.cues.length + track.loops.length : 0);

  type Mode = "cues" | "loop" | "memory" | "tempo";
  let chosen = $state<Mode>("cues");
  // The beatgrid tools are the deck's own switch (its Done leaves them).
  const mode = $derived<Mode | "grid">(d.gridEdit ? "grid" : chosen);
  const modes: [Mode | "grid", string, string][] = [
    ["cues", "Cues", "Hot cues A to H"],
    ["loop", "Loop", "Loop in and out, auto loop, quantize"],
    ["memory", "Mem", "Memory cues, quantize, the cue list"],
    ["tempo", "Key", "Pitch bend, Master Tempo, key and key sync"],
    ["grid", "Grid", "Beatgrid tools"],
  ];
  function pick(m: Mode | "grid") {
    if (m === "grid") {
      if (d.loaded) d.gridEdit = true;
      return;
    }
    d.gridEdit = false;
    chosen = m;
  }

  // Not enough room for the five tabs beside the pads: one button with a
  // menu. Tools that don't fit beside play and CUE then get their own row,
  // in the overview's place (the grid tools always do).
  let width = $state(0);
  const narrow = $derived(width > 0 && width < 500);
  const ownRow = $derived(mode === "grid" || (mode !== "cues" && width > 0 && width < 390));
  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function modeMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      x: r.left,
      y: r.bottom + 4,
      items: modes.map(([m, name, hint]) => ({ label: name, hint, action: () => pick(m), disabled: m === "grid" && !d.loaded })),
    };
  }

  const ranges = [8, 16, 50];
  const nextRange = () => void setTempoRange(deck, ranges[(ranges.indexOf(d.tempoRange) + 1) % ranges.length]);
</script>

<div class="block" class:left data-deck={deck} use:deckDrop={deck} role="group" aria-label="Deck {letter(deck)}">
  <div class="main" class:own-row={ownRow} bind:clientWidth={width}>
    <div class="head">
      <span class="letter">{letter(deck)}</span>
      {#if track && ui.showArtwork}<Cover url={d.artUrl} size={28} />{/if}
      <div class="title">
        {#if d.loading}
          <span class="muted">Loading…</span>
        {:else if d.error}
          <span class="err" title={d.error}>{d.error}</span>
        {:else if track}
          <b title={track.location}>{track.title}</b>
          <span class="muted">{track.artist}</span>
        {:else}
          <b class="muted">Empty</b>
          <span class="muted">Drag a track here or double-click one</span>
        {/if}
      </div>
      <button
        class="link load"
        disabled={ui.selectedTrackId === null || d.playing}
        onclick={() => ui.selectedTrackId !== null && load(deck, ui.selectedTrackId)}
        title={d.playing ? "Stop this deck to load another track" : "Load the track selected in the list into this deck"}
      >
        Load
      </button>
      <EditedTag {deck} short={narrow} />
      {#if track}
        <DeckTime {deck} />
        <span class="key" class:changed={d.keyShift !== 0 || (!d.keylock && d.tempo !== 1)} title="Key (as it sounds now)">{key ? displayKey(formatKey(key), ui.keyNotation) : "–"}</span>
      {/if}
    </div>

    <!-- Controls other features put on a deck (e.g. DVS). -->
    {#each deckWidgets as Widget, i (i)}<Widget {deck} />{/each}

    <div class="overview"><DeckOverview {deck} /></div>
    <div class="wave"><DeckWave {deck} plain /></div>

    <div class="row">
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
        onclick={(e) => e.detail === 0 && togglePlay(deck)}
        disabled={!d.loaded}
        title="Play / pause"
        aria-label={d.playing ? "Pause" : "Play"}
      >
        {d.playing ? "❚❚" : "▶"}
      </button>

      <div class="pads" role="group" aria-label={modes.find((m) => m[0] === mode)?.[2]}>
        {#if mode === "cues"}
          <HotCues {deck} pads />
        {:else if mode === "loop" || mode === "memory"}
          <div class="tools">
            {#if mode === "loop"}
              <DeckLoops {deck} />
            {:else}
              <button class="tool" onclick={() => callMemory(deck, -1)} disabled={!d.loaded} title="Previous memory cue" aria-label="Previous memory cue">◁</button>
              <button
                class="tool mem"
                class:del={onMemory}
                onclick={() => toggleMemoryCue(deck)}
                disabled={!d.loaded}
                title={onMemory ? "Delete this memory cue" : "Store a memory cue here (the cue point when stopped)"}
              >
                {onMemory ? "DELETE" : "MEMORY"}
              </button>
              <button class="tool" onclick={() => callMemory(deck, 1)} disabled={!d.loaded} title="Next memory cue" aria-label="Next memory cue">▷</button>
              <button
                class="tool"
                class:on={d.cueList}
                disabled={!d.loaded}
                onclick={() => (d.cueList = !d.cueList)}
                title="The track's cues and saved loops: go to one, name it, change its colour, delete it"
              >
                CUES{#if cueCount}<span class="count">{cueCount}</span>{/if}
              </button>
            {/if}
            <button
              class="tool q"
              class:on={view.quantize}
              onclick={() => setQuantize(!view.quantize)}
              title="Quantize: new cues snap to the nearest beat, and hot cue jumps keep the beat"
            >
              Q
            </button>
          </div>
        {:else if mode === "tempo"}
          <DeckMix {deck} mixing part="pads" />
        {:else}
          <DeckGrid {deck} />
        {/if}
      </div>

      {#if narrow}
        <button class="mode" onclick={modeMenu} title="What the pads do" aria-label="Pads: {modes.find((m) => m[0] === mode)?.[1]}">
          {modes.find((m) => m[0] === mode)?.[1]} <span aria-hidden="true">▾</span>
        </button>
      {:else}
        <div class="subnav small modes" role="group" aria-label="What the pads do">
          {#each modes as [m, name, hint] (m)}
            <button class:on={mode === m} disabled={m === "grid" && !d.loaded} onclick={() => pick(m)} title={hint}>{name}</button>
          {/each}
        </div>
      {/if}
    </div>
    <!-- Covers the deck below its title; the tempo column stays. -->
    {#if d.cueList && d.loaded}<div class="cuelist"><DeckCues {deck} /></div>{/if}
  </div>

  <div class="tempo" role="group" aria-label="Tempo">
    <button
      class="tool"
      class:on={d.sync}
      disabled={!d.loaded}
      onclick={(e) => syncButton(deck, e.shiftKey)}
      title={view.syncButton === "shift" ? "Sync: match the master deck. Shift+click switches sync off" : "Sync: match the master deck's tempo and lock onto its beats (Settings → Player & mixer: bar, beat or tempo only)"}
    >
      SYNC
    </button>
    <div
      class="phase"
      class:locked={phase !== null && Math.abs(phase) < 0.02}
      title={phase === null ? "Phase against the master (needs beatgrids on both decks)" : `Beats ${phase > 0 ? "ahead of" : "behind"} the master by ${Math.abs(phase * 100).toFixed(0)}% of a beat`}
      aria-label="Phase meter"
    >
      {#if phase !== null}<span class="dot" style="left: {50 + phase * 100}%"></span>{/if}
    </div>
    <b class="bpm" class:changed={d.tempo !== 1} title={track?.bpm ? `Track: ${track.bpm.toFixed(2)} BPM` : "No tempo"}>{bpm ? bpm.toFixed(1) : "–"}</b>
    <button class="range" onclick={nextRange} title="Tempo {pct >= 0 ? '+' : '−'}{Math.abs(pct).toFixed(2)} %. Fader range ±{d.tempoRange} %: click for ±8, ±16 or ±50 %">
      {pct >= 0 ? "+" : "−"}{Math.abs(pct).toFixed(1)}% <span class="muted">±{d.tempoRange}</span>
    </button>
    <PitchFader
      vertical
      value={pct}
      range={d.tempoRange}
      disabled={!d.loaded || following}
      title={following ? "Synced: the tempo follows the master" : "Tempo: drag down for faster (Shift for fine), scroll or arrow keys; double-click for 0 %"}
      onchange={(p) => setTempo(deck, 1 + p / 100)}
    />
    <button
      class="tool master"
      class:on={isMaster}
      disabled={!d.loaded}
      onclick={() => setMaster(isMaster ? null : deck)}
      title="Make this the tempo master that synced decks follow"
    >
      MASTER
    </button>
  </div>

  {#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
</div>

<style>
  /* A fixed height (set by the player): the waveform takes what's left, so
     nothing a mode shows ever makes the player grow. The deck's colour is a
     thin edge on the outer side. */
  .block {
    display: flex;
    gap: 8px;
    height: var(--block-h);
    min-width: 0;
    padding: 0 0 0 7px;
    border-left: 2px solid var(--deck);
    font-size: 12px;
  }
  .block:not(.left) {
    flex-direction: row;
    padding: 0 7px 0 0;
    border-left: none;
    border-right: 2px solid var(--deck);
  }
  .block:global(.drop-hover) {
    outline: 2px dashed var(--accent);
    outline-offset: 2px;
  }
  .main {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    container-type: inline-size;
  }
  .left .tempo {
    order: -1;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 29px;
    flex: none;
    white-space: nowrap;
  }
  .letter {
    flex: none;
    min-width: 18px;
    line-height: 18px;
    text-align: center;
    border-radius: 4px;
    background: var(--deck);
    color: var(--deck-text);
    font-weight: 700;
    font-size: 11px;
  }
  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 14px;
  }
  .title > * {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .title .muted {
    font-size: 11px;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
  }
  .load {
    flex: none;
    font-size: 11px;
  }
  .load:disabled {
    visibility: hidden;
  }
  .head :global(.time) {
    flex-direction: column;
    gap: 0;
    align-items: flex-end;
    line-height: 14px;
    min-width: 46px;
  }
  .key {
    flex: none;
    min-width: 26px;
    text-align: right;
    font-weight: 700;
    font-size: 13px;
  }
  .changed {
    color: var(--accent);
  }
  .overview :global(.overview-box) {
    height: 14px;
  }
  .overview {
    flex: none;
  }
  .wave {
    flex: 1;
    min-height: 0;
  }
  /* Tools on a row of their own: the overview makes way, and play and CUE
     stay where they are. */
  .own-row .overview {
    display: none;
  }
  .own-row .row {
    flex-wrap: wrap;
    row-gap: 3px;
  }
  .own-row .pads {
    order: -1;
    flex: 1 0 100%;
  }
  .own-row .mode,
  .own-row .modes {
    margin-left: auto;
  }
  .left .own-row .mode,
  .left .own-row .modes {
    margin: 0 auto 0 0;
  }
  /* The grid tools in one short row (the mode switch leaves them). */
  .pads :global(.grid) {
    flex-wrap: nowrap;
    justify-content: center;
    gap: 6px;
    min-height: 0;
  }
  .pads :global(.grid .label),
  .pads :global(.grid .muted),
  .pads :global(.grid .done) {
    display: none;
  }
  .pads :global(.grid .group) {
    flex: 0 1 auto;
    flex-wrap: nowrap;
    min-width: 0;
  }
  .pads :global(.grid button) {
    flex: 0 1 auto;
    min-width: 18px;
    height: 26px;
    padding: 0 4px;
    white-space: nowrap;
    font-size: 11px;
  }
  .pads :global(.grid .bpm) {
    flex: 0 1 52px;
    width: 52px;
    min-width: 36px;
    height: 26px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 5px;
    flex: none;
    min-height: 26px;
  }
  .left .row {
    flex-direction: row-reverse;
  }
  .pads {
    flex: 1;
    min-width: 0;
  }
  .tools {
    display: flex;
    gap: 3px;
    justify-content: center;
  }
  .tools :global(.loops) {
    flex: 1;
    min-width: 0;
  }
  .tools :global(.loops button) {
    flex: 1 1 auto;
    min-width: 0;
    height: 26px;
    padding: 0 2px;
  }
  .modes {
    flex: none;
  }
  .modes button {
    padding-inline: 7px;
  }
  /* Player buttons (see Player). */
  .cue,
  .play,
  .tool,
  .mode {
    font: inherit;
    flex: none;
    height: 26px;
    padding: 0 6px;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.03em;
    border-radius: var(--pb-radius);
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
    cursor: pointer;
    white-space: nowrap;
  }
  .cue:not(:disabled):active,
  .play:not(:disabled):active,
  .tool:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .cue,
  .play {
    width: 46px;
  }
  @container (width < 390px) {
    .cue,
    .play {
      width: 36px;
      padding: 0;
    }
    .mode {
      width: 48px;
    }
  }
  .cue {
    color: color-mix(in srgb, #ffb454 65%, var(--text));
    border-color: color-mix(in srgb, #ffb454 70%, transparent);
  }
  .play {
    color: var(--ok);
    border-color: color-mix(in srgb, var(--ok) 70%, transparent);
    font-size: 13px;
  }
  .play.on {
    background: var(--ok-bg);
  }
  .mode {
    width: 52px;
    padding: 0;
    color: var(--muted);
  }
  .tool.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
  .mem {
    min-width: 58px;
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
  .q {
    min-width: 28px;
  }
  .tempo {
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    width: 54px;
    min-height: 0;
  }
  .tempo .tool {
    width: 100%;
    height: 20px;
    padding: 0;
  }
  .tempo .master.on {
    background: #ffb454;
    border-color: #ffb454;
    color: #000;
  }
  .phase {
    position: relative;
    width: 100%;
    height: 4px;
    flex: none;
    border-radius: 2px;
    background: var(--bg);
    overflow: hidden;
  }
  /* The middle: on the beat. */
  .phase::before {
    content: "";
    position: absolute;
    left: 50%;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--muted);
  }
  .phase .dot {
    position: absolute;
    top: 0;
    width: 6px;
    height: 4px;
    margin-left: -3px;
    border-radius: 2px;
    background: #ffb454;
  }
  .phase.locked .dot {
    background: var(--ok);
  }
  .bpm {
    font-size: 14px;
    line-height: 15px;
    font-variant-numeric: tabular-nums;
  }
  .range {
    flex: none;
    padding: 0;
    border: none;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 9px;
    line-height: 11px;
    white-space: nowrap;
    cursor: pointer;
    font-variant-numeric: tabular-nums;
  }
  .cuelist {
    position: absolute;
    inset: 31px 0 0;
    overflow-y: auto;
    background: var(--panel);
    z-index: 4;
  }
</style>
