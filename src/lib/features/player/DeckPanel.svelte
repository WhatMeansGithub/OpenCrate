<script lang="ts">
  // A deck's controls: hot cues (click an empty one to set it, right-click
  // to change it), track info, the overview (click to jump), transport with
  // memory cues and quantize, and the mixing or grid tools. With one deck
  // also its EQ and channel strip (with two or four they're in the mixer
  // between the decks). Decks left of the mixer are mirrored, so CUE and play
  // sit next to it.
  import { getContext, onDestroy, onMount } from "svelte";
  import type { AppContext } from "$lib/features/types";
  import {
    CUE_COLORS,
    FrameGate,
    callMemory,
    cueDown,
    cueUp,
    decks,
    deleteCue,
    flushEdits,
    hotCue,
    letter,
    livePosition,
    load,
    memoryHere,
    revertEdits,
    seek,
    setCueColor,
    setHotCue,
    setPfl,
    setQuantize,
    soundingKey,
    toggleMemoryCue,
    togglePlay,
    view,
    waveData,
  } from "./playback.svelte";
  import { ui } from "$lib/ui.svelte";
  import { deckWidgets } from "$lib/deckWidgets";
  import type { Cue } from "$lib/features/player/api";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import DeckGrid from "./DeckGrid.svelte";
  import { OverviewRenderer, prepareCanvas } from "./render";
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
    /** Show "Load selected" (two or four decks). */
    loadButton?: boolean;
    /** Two or four decks: sync, master and key sync; the mixer has the EQ. */
    mixing?: boolean;
    /** Left of the mixer: controls right to left. */
    mirrored?: boolean;
  }
  let { deck, loadButton = false, mixing = false, mirrored = false }: Props = $props();
  // Narrow decks show their tools a page at a time (no extra height).
  let width = $state(0);
  const paged = $derived(mixing && width > 0 && width < 340);
  let page = $state<"tempo" | "cues">("tempo");
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);
  // Hot cues A-H as a strip of bars, lit in their colour when set (like
  // the pads on a CDJ or SC6000).
  const hotCues = $derived(Array.from({ length: 8 }, (_, slot) => track?.cues.find((c) => c.slot === slot) ?? null));
  const cueColor = (c: { color: { r: number; g: number; b: number } | null }) =>
    c.color ? `rgb(${c.color.r},${c.color.g},${c.color.b})` : "#3ddc84";
  const bpm = $derived(track?.bpm ? track.bpm * d.tempo : null);
  const onMemory = $derived((d.positionMs, d.editRev, memoryHere(deck)));
  const edited = $derived(track ? track.edited.cues || track.edited.loops || track.edited.beatgrid : false);
  const cueCount = $derived(track ? track.cues.length + track.loops.length : 0);

  // Right-click menus: a hot cue's colour / delete; reverting edits.
  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function cueMenu(e: MouseEvent, slot: number, hc: Cue | null) {
    e.preventDefault();
    if (!d.loaded) return;
    const items: MenuItem[] = hc
      ? [
          { label: `Delete hot cue ${letter(slot)}`, action: () => deleteCue(deck, hc) },
          { label: `Move hot cue ${letter(slot)} here`, action: () => setHotCue(deck, slot) },
          { label: "Name it…", action: () => (d.cueList = true), hint: "In the cue list" },
          ...CUE_COLORS.map((c) => ({ label: `Colour: ${c.name}`, action: () => setCueColor(deck, hc, c.color) })),
        ]
      : [{ label: `Set hot cue ${letter(slot)} here`, action: () => setHotCue(deck, slot) }];
    menu = { x: e.clientX, y: e.clientY, items };
  }
  const app = getContext<AppContext>("krate-app");
  function editedMenu(e: MouseEvent) {
    if (!track) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      x: r.left,
      y: r.bottom + 4,
      items: [
        { label: "Use the library's cues again", action: () => revertEdits(deck, "cues"), disabled: !track.edited.cues },
        { label: "Use the library's loops again", action: () => revertEdits(deck, "loops"), disabled: !track.edited.loops },
        { label: "Use the library's beatgrid again", action: () => revertEdits(deck, "beatgrid"), disabled: !track.edited.beatgrid },
      ],
    };
  }
  const key = $derived(soundingKey(deck));

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }

  // Overview and time display update outside Svelte's rendering, and only
  // when they changed.
  let overview: HTMLCanvasElement | undefined = $state();
  let elapsed: HTMLSpanElement | undefined = $state();
  let remaining: HTMLSpanElement | undefined = $state();
  let renderer: OverviewRenderer | null = null;
  let rendererVersion = -1;
  let lastKey = "";
  let lastTime = "";
  let frame = 0;
  const gate = new FrameGate();
  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (!gate.due(now)) return;
    const pos = livePosition(d);
    const duration = d.loaded?.duration_ms ?? 0;
    // Dynamic time: scaled by the tempo fader, so it shows real time.
    const scale = view.timeFormat === "dynamic" && d.tempo > 0 ? 1 / d.tempo : 1;
    const time = `${fmt(pos * scale)}|-${fmt((duration - pos) * scale)}`;
    if (time !== lastTime && elapsed && remaining) {
      lastTime = time;
      elapsed.textContent = fmt(pos * scale);
      remaining.textContent = `-${fmt((duration - pos) * scale)}`;
    }
    if (!overview) return;
    if (d.version !== rendererVersion) {
      const data = waveData[deck];
      renderer = data ? new OverviewRenderer(data) : null;
      rendererVersion = d.version;
      lastKey = "";
    }
    // The playhead moves about one pixel per second; redraw only then.
    const px = duration ? Math.round((pos / duration) * overview.clientWidth) : 0;
    const key = `${px}|${overview.clientWidth}|${overview.clientHeight}|${view.waveformStyle}|${rendererVersion}|${d.editRev}|${document.documentElement.dataset.theme}|${d.loop?.start}|${d.loop?.end}|${d.looping}`;
    if (key === lastKey) return;
    lastKey = key;
    const { ctx, w, h, ratio } = prepareCanvas(overview);
    renderer?.draw(ctx, w, h, ratio, pos, view.waveformStyle, d.editRev, { loop: d.loop, on: d.looping, inMs: null });
  }
  onMount(() => (frame = requestAnimationFrame(draw)));
  onDestroy(() => cancelAnimationFrame(frame));

  function clickOverview(e: MouseEvent) {
    if (!d.loaded || !overview) return;
    const rect = overview.getBoundingClientRect();
    seek(deck, ((e.clientX - rect.left) / rect.width) * d.loaded.duration_ms);
  }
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

<div class="panel" class:mirrored use:deckDrop={deck}>
  <div class="body">
    <div class="main" bind:clientWidth={width}>
      <div class="hotcues" role="group" aria-label="Hot cues">
        {#each hotCues as hc, slot (slot)}
          <button
            class="hc"
            class:set={hc}
            style={hc ? `--hc: ${cueColor(hc)}` : ""}
            disabled={!d.loaded}
            onpointerdown={(e) => e.button === 0 && (hc ? hotCue(deck, hc.position_ms) : setHotCue(deck, slot))}
            onclick={(e) => e.detail === 0 && (hc ? hotCue(deck, hc.position_ms) : setHotCue(deck, slot))}
            oncontextmenu={(e) => cueMenu(e, slot, hc)}
            title={hc
              ? `Hot cue ${letter(slot)}${hc.name ? `: ${hc.name}` : ""} (${fmt(hc.position_ms)}): click to jump and play, right-click to change`
              : `Hot cue ${letter(slot)}: click to set it here`}
          >
            {letter(slot)}{#if hc?.name}<span class="hcname">{hc.name}</span>{/if}
          </button>
        {/each}
      </div>
      <div class="info">
        <span class="letter">{letter(deck)}</span>
        {#if track && ui.showArtwork}<Cover url={d.artUrl} />{/if}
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
            {#if edited}
              <button class="tag" onclick={editedMenu} title="Cues, loops or beatgrid edited here and not in your DJ library yet: saved into it automatically (when its app is closed). Click to undo.">EDITED</button>
            {/if}
          {/if}
          <span class="time" title={view.timeFormat === "dynamic" ? "Elapsed / remaining at the current tempo" : "Elapsed / remaining (track time)"}>
            <span class="elapsed" bind:this={elapsed}>0:00.0</span>
            <span class="muted" bind:this={remaining}>-0:00.0</span>
          </span>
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

      <div class="overview-box">
        <canvas class="overview" bind:this={overview} onclick={clickOverview} aria-label="Track overview: click to jump"></canvas>
      </div>

      {#if paged}
        <div class="controls">
          {@render transport()}
          <DeckMix {deck} {mixing} part="sync" />
        </div>
        {#if d.gridEdit}
          <DeckGrid {deck} />
        {:else}
          <DeckPages bind:page />
          <!-- Both pages in one place, so switching never changes the height. -->
          <div class="pager">
            <div class="page" class:off={page !== "tempo"}><DeckMix {deck} {mixing} part="tempo" /></div>
            <div class="page controls" class:off={page !== "cues"}>{@render cueTools()}</div>
          </div>
        {/if}
      {:else}
        <div class="controls">
          {@render transport()}
          {@render cueTools()}
          {#if !mixing}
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
            <!-- One deck: the tempo tools share this row (two decks: own row). -->
            {#if !d.gridEdit}<DeckMix {deck} inline />{/if}
            <div class="eqslot"><DeckEq {deck} /></div>
          {/if}
        </div>
        {#if d.gridEdit}
          <DeckGrid {deck} />
        {:else if mixing}
          <DeckMix {deck} {mixing} />
        {/if}
      {/if}
    </div>
    {#if !mixing}<ChannelStrip {deck} />{/if}
  </div>
  {#if d.cueList && d.loaded}<DeckCues {deck} />{/if}
  {#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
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
  /* Left of the mixer: the rows run right to left, towards it. Text and the
     order inside a group of buttons stay as they are. */
  .mirrored .info,
  .mirrored .stats,
  .mirrored .controls,
  .mirrored :global(.mix),
  .mirrored :global(.grid),
  .mirrored :global(.dvs) {
    flex-direction: row-reverse;
  }
  .mirrored .title {
    text-align: right;
  }
  .mirrored .time {
    justify-content: flex-start;
  }
  .mirrored .eqslot {
    margin: 0 auto 0 0;
  }
  .stats {
    display: contents;
  }
  .pager {
    display: grid;
  }
  .page {
    grid-area: 1 / 1;
    align-self: start;
    justify-content: center;
    min-width: 0;
  }
  .page :global(.mix) {
    justify-content: center;
  }
  .page.off {
    visibility: hidden;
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
  .tag {
    box-shadow: none;
    flex: none;
    height: 18px;
    padding: 0 6px;
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 0.05em;
    border-color: var(--accent);
    color: var(--accent);
    background: none;
  }
  .hotcues {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 3px;
  }
  .hc {
    box-shadow: none;
    height: 14px;
    padding: 0 5px;
    border-radius: 3px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
    font: inherit;
    font-size: 9px;
    font-weight: 700;
    line-height: 12px;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .hc:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .hc:not(.set):not(:disabled) {
    cursor: pointer;
  }
  .hc:not(.set):not(:disabled):hover {
    border-color: var(--accent);
    color: var(--text);
  }
  .hc.set {
    background: var(--hc);
    border-color: var(--hc);
    color: #000;
    cursor: pointer;
    box-shadow: 0 0 6px color-mix(in srgb, var(--hc) 55%, transparent);
  }
  .hc.set:hover {
    filter: brightness(1.15);
  }
  .hc.set:active {
    filter: brightness(0.9);
  }
  .hcname {
    font-weight: 500;
    margin-left: 5px;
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
    background: var(--accent);
    color: var(--accent-text);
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
  .stat,
  .time {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .time {
    display: flex;
    gap: 6px;
    min-width: 118px;
    justify-content: flex-end;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
  }
  /* The canvas is pinned to its box (see DeckWave). */
  .overview-box {
    position: relative;
    height: 24px;
    min-width: 0;
  }
  .overview {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    background: var(--bg);
    border-radius: 3px;
    cursor: pointer;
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
  /* Narrow decks (last, so these win over the rules above). */
  @container (width < 440px) {
    .info {
      gap: 7px;
    }
    .time {
      min-width: 0;
    }
    .wide {
      display: none;
    }
  }
  @container (width < 340px) {
    /* The title gets the first line, the numbers the second. */
    .info {
      flex-wrap: wrap;
      height: auto;
      row-gap: 2px;
    }
    .title {
      flex-basis: 30px;
    }
    .load {
      order: 1;
    }
    .stats {
      display: flex;
      align-items: center;
      gap: 8px;
      flex-basis: 100%;
      order: 2;
      height: 18px;
    }
    .stats .time {
      margin-left: auto;
    }
    .mirrored .stats .time {
      margin: 0 auto 0 0;
    }
    .hcname {
      display: none;
    }
    .controls {
      gap: 4px;
    }
    .cue,
    .play {
      width: 40px;
    }
    /* The loop buttons may take two lines. */
    .controls :global(.loops) {
      flex-wrap: wrap;
      flex: 0 1 auto;
      justify-content: center;
    }
  }
  /* Narrower still: only the time left, then no "BPM". */
  @container (width < 290px) {
    .stats {
      gap: 6px;
    }
    .stats .time {
      min-width: 0;
    }
    .elapsed {
      display: none;
    }
  }
  @container (width < 190px) {
    /* CUE, play, SYNC and MASTER on one line (the phase meter gives way). */
    .controls:not(.page) {
      gap: 2px;
    }
    .controls .cue,
    .controls .play {
      width: 30px;
      padding: 0;
    }
    .controls :global(.mix.split) {
      gap: 2px;
    }
    .controls :global(.mix.split .tog) {
      padding: 0 2px;
    }
    .controls :global(.mix.split .phase) {
      display: none;
    }
    .info {
      column-gap: 4px;
    }
    .load {
      padding: 2px 5px;
    }
    .unit {
      display: none;
    }
    .stats .stat,
    .stats .time {
      font-size: 12px;
    }
  }
</style>
