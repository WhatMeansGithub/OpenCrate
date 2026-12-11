<script lang="ts">
  // The player area at the bottom of the window (performance mode: at the
  // top, over the library). 1 deck: waveform + controls. 2 decks: both
  // waveforms stacked full-width (like Rekordbox), below them the decks on
  // either side of the mixer. 4 decks: the waveforms two by two, and C A
  // mixer B D. Minimized: one line per loaded deck with play/pause, title,
  // time and overview.
  import { onMount, setContext, untrack } from "svelte";
  import type { AppContext } from "$lib/features/types";
  import { getSettings, type PlayerLayout } from "$lib/api";
  import DeckPanel from "./DeckPanel.svelte";
  import DeckWave from "./DeckWave.svelte";
  import MiniDeck from "./MiniDeck.svelte";
  import MixerBar from "./MixerBar.svelte";
  import Mixer from "./Mixer.svelte";
  import { ui } from "$lib/ui.svelte";
  import { changeLayout, deckCount, decks, fps, initMixer, saveSettings, setLayout, view } from "./playback.svelte";

  interface Props {
    /** The screen that's open ("library", "sync", ...). */
    page: string;
    ctx: AppContext;
  }
  let { page, ctx }: Props = $props();
  // For the decks' links to other screens (e.g. saving edits in Sync).
  setContext<AppContext>("krate-app", {
    refreshLibraries: () => ctx.refreshLibraries(),
    show: (tab, section) => ctx.show(tab, section),
    subTabs: (parent) => ctx.subTabs(parent),
  });

  onMount(() => {
    getSettings()
      .then((s) => {
        // The old "Simple" player is now the minimized one.
        const simple = s.player_layout === "simple";
        view.layout = simple ? "single" : s.player_layout;
        view.minimizeElsewhere = s.player_minimize_elsewhere;
        view.minimized =
          s.player_start === "minimized" || (s.player_start === "remember" && (s.player_minimized || simple));
      })
      .catch(() => {});
    initMixer();
  });

  // "Minimize on other screens": collapse when leaving the library and
  // open again on the way back (unless the user had it minimized anyway).
  let autoMinimized = false;
  $effect(() => {
    const elsewhere = page !== "library";
    if (!view.minimizeElsewhere) return;
    untrack(() => {
      if (elsewhere && !view.minimized) {
        view.minimized = true;
        autoMinimized = true;
      } else if (!elsewhere && autoMinimized) {
        view.minimized = false;
        autoMinimized = false;
      }
    });
  });

  function toggle() {
    view.minimized = !view.minimized;
    autoMinimized = false;
    saveSettings({ player_minimized: view.minimized });
  }

  async function chooseLayout(id: PlayerLayout) {
    if (await changeLayout(id)) await setLayout(id);
  }
  const layouts: [PlayerLayout, string, string][] = [
    ["single", "1 deck", "One deck with the full waveform, hot cues and scratching"],
    ["double", "2 decks", "Two decks with their waveforms stacked, for mixing"],
    ["quad", "4 decks", "Four decks around the mixer"],
  ];
  $effect(() => {
    ui.deckCount = deckCount();
  });

  // Performance mode: only on the library (the other screens keep their tab
  // bar and the player at the bottom). It can't be minimized there; what was
  // chosen before comes back when it's switched off.
  const performing = $derived(ui.performance && page === "library");
  const minimized = $derived(view.minimized && !performing);
  function togglePerformance() {
    ui.performance = !ui.performance;
    if (ui.performance) ctx.show("library");
    void saveSettings({ player_performance: ui.performance });
  }

  // The mixer has room for knobs beside the faders.
  let width = $state(0);
  const wideMixer = $derived(view.layout !== "quad" || width >= 1250);
  // Left to right: the mixer sits in the middle.
  const left = $derived(view.layout === "quad" ? [2, 0] : [0]);
  const right = $derived(view.layout === "quad" ? [1, 3] : [1]);
  // Minimized: every loaded deck (deck B may still play in 1-deck mode).
  const loaded = $derived(decks.map((d, i) => (d.loaded ? i : -1)).filter((i) => i >= 0));
</script>

<section class="player" class:minimized class:performing bind:clientWidth={width} aria-label="Player">
  <header>
    <button class="collapse" onclick={toggle} disabled={performing} aria-expanded={!minimized} title={performing ? "Performance mode keeps the player open" : minimized ? "Show the player" : "Minimize the player"}>
      {#if !performing}
        <svg viewBox="0 0 12 12" width="10" height="10" aria-hidden="true" class:down={!minimized}>
          <path d="M2 8 L6 4 L10 8" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      {/if}
      <span class="name">Player</span>
    </button>
    {#if minimized}
      <div class="minis">
        {#each loaded as i (i)}
          <MiniDeck deck={i} />
        {/each}
      </div>
    {:else}
      {#if fps.show}
        <span class="fps" title="Display refreshes per second · waveform frames drawn per second (any deck)">
          {fps.display} Hz · {fps.drawn} fps
        </span>
      {/if}
      <div class="tools">
        <div class="subnav small" role="group" aria-label="Player layout">
          {#each layouts as [id, name, hint] (id)}
            <button class:on={view.layout === id} onclick={() => chooseLayout(id)} title={hint}>{name}</button>
          {/each}
        </div>
        <button
          class="{ui.performance ? 'primary' : 'secondary'} compact"
          onclick={togglePerformance}
          aria-pressed={ui.performance}
          title="Performance mode: the player on top, the library below, without the tab bar"
        >
          Performance
        </button>
      </div>
    {/if}
  </header>

  {#if view.audioProblem}
    <p class="audio-problem" role="alert">{view.audioProblem}</p>
  {/if}
  {#if !minimized}
    {#if view.layout !== "double" && view.layout !== "quad"}
      <div class="waves one"><DeckWave deck={0} /></div>
      <DeckPanel deck={0} />
      <MixerBar />
    {:else}
      <div class="waves" class:two={view.layout === "double"} class:four={view.layout === "quad"}>
        {#each { length: deckCount() } as _, i (i)}
          <DeckWave deck={i} />
        {/each}
      </div>
      <div class="decks" class:four={view.layout === "quad"}>
        {#each left as i (i)}
          <DeckPanel deck={i} loadButton mixing mirrored />
        {/each}
        <Mixer channels={[...left, ...right]} wide={wideMixer} />
        {#each right as i (i)}
          <DeckPanel deck={i} loadButton mixing />
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .player {
    /* Shared look of the deck buttons: flat, small corners, a faint
       top-lit shade and a soft shadow; pressed buttons sink in. */
    --pb-radius: 3px;
    --pb-bg: linear-gradient(to bottom, color-mix(in srgb, var(--text) 6%, var(--bg)), var(--bg));
    --pb-depth: inset 0 1px 0 color-mix(in srgb, var(--text) 9%, transparent), 0 1px 2px rgba(0, 0, 0, 0.35);
    --pb-pressed: inset 0 1px 3px rgba(0, 0, 0, 0.55);
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 6px 12px 10px;
    border-top: 1px solid var(--border);
    background: var(--panel);
  }
  .player.minimized {
    padding-bottom: 6px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 24px;
  }
  .collapse {
    display: flex;
    align-items: center;
    gap: 6px;
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    padding: 2px 4px;
    margin-left: -4px;
    border-radius: 4px;
    cursor: pointer;
    flex: none;
  }
  .collapse:hover {
    background: var(--hover);
    color: var(--text);
  }
  .collapse svg {
    transition: transform 0.15s;
  }
  .collapse svg.down {
    transform: rotate(180deg);
  }
  .name {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  .minis {
    flex: 1;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 4px 24px;
    min-width: 0;
  }
  .audio-problem {
    margin: 0;
    padding: 6px 10px;
    border-radius: 3px;
    background: color-mix(in srgb, var(--danger) 18%, transparent);
    border: 1px solid var(--danger);
    font-size: 12px;
  }
  .fps {
    margin-left: auto;
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }
  .waves {
    display: grid;
    flex: none;
    gap: 3px;
  }
  .waves.one {
    height: 96px;
  }
  .waves.two {
    grid-template-rows: 72px 72px;
  }
  /* Four: A and B over C and D, each half as wide. */
  .waves.four {
    grid-template-columns: 1fr 1fr;
    grid-template-rows: 72px 72px;
  }
  .decks {
    display: grid;
    flex: none;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    gap: 8px;
  }
  .decks.four {
    grid-template-columns: repeat(2, minmax(0, 1fr)) auto repeat(2, minmax(0, 1fr));
  }
  .decks.four > :global(.panel + .panel) {
    border-left: 1px solid var(--border);
    padding-left: 8px;
  }

  /* Four decks in a small window: every pixel counts. */
  @media (max-width: 1100px) {
    .decks.four {
      gap: 6px;
    }
    .decks.four > :global(.panel + .panel) {
      padding-left: 3px;
    }
  }

  /* On top of the window, over the library; the waveforms get more room. */
  .player.performing {
    order: -1;
    border-top: none;
    border-bottom: 1px solid var(--border);
  }
  .performing .waves.one {
    height: clamp(96px, 17vh, 170px);
  }
  .performing .waves.two,
  .performing .waves.four {
    grid-template-rows: repeat(2, clamp(72px, 11vh, 116px));
  }
  .collapse:disabled {
    cursor: default;
    background: none;
    color: var(--muted);
  }
  /* Short windows: lower waveforms, and the player scrolls rather than push
     the library off the screen. */
  @media (max-height: 760px) {
    .player {
      flex: 0 1 auto;
      min-height: 0;
      overflow-y: auto;
    }
    .player > header {
      flex: none;
    }
    .waves.two,
    .waves.four,
    .performing .waves.two,
    .performing .waves.four {
      grid-template-rows: 52px 52px;
    }
    .performing .waves.one {
      height: 80px;
    }
  }
  /* The smallest window. After the rules above, so it wins. */
  @media (max-height: 640px) {
    .player {
      gap: 5px;
      padding-block: 4px 6px;
    }
  }
</style>
