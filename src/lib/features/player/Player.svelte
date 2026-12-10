<script lang="ts">
  // The player area at the bottom of the window. 1 deck: waveform +
  // controls. 2 decks: both waveforms stacked full-width (like Rekordbox),
  // the two decks' controls side by side below. Minimized: one line per
  // loaded deck with play/pause, title, time and overview.
  import { onMount, setContext, untrack } from "svelte";
  import type { AppContext } from "$lib/features/types";
  import { getSettings, type PlayerLayout } from "$lib/api";
  import DeckPanel from "./DeckPanel.svelte";
  import DeckWave from "./DeckWave.svelte";
  import MiniDeck from "./MiniDeck.svelte";
  import MixerBar from "./MixerBar.svelte";
  import { ask } from "$lib/dialog.svelte";
  import { decks, fps, initMixer, pause, saveSettings, setCrossfader, setLayout, setMaster, view } from "./playback.svelte";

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

  /** Going to one deck stops deck B (it would play on, out of sight). */
  async function chooseLayout(id: PlayerLayout) {
    if (id !== "double" && view.layout === "double" && decks[1].playing) {
      const ok = await ask("Deck B is playing. With one deck it would play on out of sight, so it stops.", {
        title: "Stop deck B?",
        kind: "warning",
        okLabel: "Stop deck B",
      });
      if (!ok) return;
      await pause(1);
    }
    // Deck A leads on its own.
    if (id !== "double" && view.master === 1) await setMaster(decks[0].loaded ? 0 : null);
    // No crossfader with one deck: it mustn't stay towards B, muting A.
    if (id !== "double" && view.crossfader !== 0) await setCrossfader(0);
    await setLayout(id);
  }
  const layouts: [PlayerLayout, string, string][] = [
    ["single", "1 deck", "One deck with the full waveform, hot cues and scratching"],
    ["double", "2 decks", "Two decks with their waveforms stacked, for mixing"],
  ];
  // Minimized: every loaded deck (deck B may still play in 1-deck mode).
  const loaded = $derived(decks.map((d, i) => (d.loaded ? i : -1)).filter((i) => i >= 0));
</script>

<section class="player" class:minimized={view.minimized} aria-label="Player">
  <header>
    <button class="collapse" onclick={toggle} aria-expanded={!view.minimized} title={view.minimized ? "Show the player" : "Minimize the player"}>
      <svg viewBox="0 0 12 12" width="10" height="10" aria-hidden="true" class:down={!view.minimized}>
        <path d="M2 8 L6 4 L10 8" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      <span class="name">Player</span>
    </button>
    {#if view.minimized}
      <div class="minis">
        {#each loaded as i (i)}
          <MiniDeck deck={i} />
        {/each}
      </div>
    {:else}
      {#if fps.show}
        <span class="fps" title="Display refreshes per second · waveform frames drawn per second (either deck)">
          {fps.display} Hz · {fps.drawn} fps
        </span>
      {/if}
      <div class="subnav compact" role="group" aria-label="Player layout">
        {#each layouts as [id, name, hint] (id)}
          <button class:on={view.layout === id} onclick={() => chooseLayout(id)} title={hint}>{name}</button>
        {/each}
      </div>
    {/if}
  </header>

  {#if view.audioProblem}
    <p class="audio-problem" role="alert">{view.audioProblem}</p>
  {/if}
  {#if !view.minimized}
    {#if view.layout !== "double"}
      <div class="waves one"><DeckWave deck={0} /></div>
      <DeckPanel deck={0} />
    {:else}
      <div class="waves two">
        <DeckWave deck={0} />
        <DeckWave deck={1} />
      </div>
      <div class="panels">
        <DeckPanel deck={0} loadButton mixing />
        <DeckPanel deck={1} loadButton mixing />
      </div>
    {/if}
    <MixerBar crossfader={view.layout === "double"} />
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
    display: flex;
    gap: 24px;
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
  /* The shared sub-menu style, small enough for the player bar. */
  .compact {
    padding: 2px;
  }
  .compact button {
    font-size: 11px;
    padding: 2px 9px;
  }
  .waves {
    display: grid;
    gap: 3px;
  }
  .waves.one {
    height: 96px;
  }
  .waves.two {
    grid-template-rows: 72px 72px;
  }
  .panels {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 3px;
  }
  .panels > :global(:last-child) {
    border-left: 1px solid var(--border);
    padding-left: 3px;
  }
</style>
