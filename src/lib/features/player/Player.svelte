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
  import { decks, initMixer, saveSettings, setLayout, view } from "./playback.svelte";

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
      <div class="segmented" role="group" aria-label="Player layout">
        {#each layouts as [id, name, hint] (id)}
          <button class:on={view.layout === id} onclick={() => setLayout(id)} title={hint}>{name}</button>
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
  {/if}
</section>

<style>
  .player {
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
    border-radius: 6px;
    background: color-mix(in srgb, var(--danger) 18%, transparent);
    border: 1px solid var(--danger);
    font-size: 12px;
  }
  .segmented {
    display: flex;
    gap: 2px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 2px;
  }
  .segmented button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    font-size: 11px;
    padding: 2px 9px;
    border-radius: 4px;
    cursor: pointer;
  }
  .segmented button.on {
    background: var(--accent-bg);
    color: var(--text);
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
    gap: 20px;
  }
  .panels > :global(:last-child) {
    border-left: 1px solid var(--border);
    padding-left: 20px;
  }
</style>
