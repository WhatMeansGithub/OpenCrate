<script lang="ts">
  // The player area at the bottom of the window. Simple: one compact deck.
  // 1 deck: waveform + controls. 2 decks: both waveforms stacked full-width
  // (like Rekordbox), the two decks' controls side by side below.
  import { onMount } from "svelte";
  import { getSettings, setSettings, type PlayerLayout } from "$lib/api";
  import DeckPanel from "./DeckPanel.svelte";
  import DeckWave from "./DeckWave.svelte";
  import { view } from "./playback.svelte";

  onMount(() => {
    getSettings()
      .then((s) => (view.layout = s.player_layout))
      .catch(() => {});
  });

  async function setLayout(layout: PlayerLayout) {
    view.layout = layout;
    try {
      const s = await getSettings();
      await setSettings({ ...s, player_layout: layout });
    } catch {
      // Still switched for this session.
    }
  }
  const layouts: [PlayerLayout, string, string][] = [
    ["simple", "Simple", "A compact player: play, cue and the track overview"],
    ["single", "1 deck", "One deck with the full waveform, hot cues and scratching"],
    ["double", "2 decks", "Two decks with their waveforms stacked, for mixing"],
  ];
</script>

<section class="player" aria-label="Player">
  <header>
    <span class="name">Player</span>
    <div class="segmented" role="group" aria-label="Player layout">
      {#each layouts as [id, name, hint] (id)}
        <button class:on={view.layout === id} onclick={() => setLayout(id)} title={hint}>{name}</button>
      {/each}
    </div>
  </header>

  {#if view.layout === "simple"}
    <DeckPanel deck={0} compact />
  {:else if view.layout === "single"}
    <div class="waves one"><DeckWave deck={0} /></div>
    <DeckPanel deck={0} />
  {:else}
    <div class="waves two">
      <DeckWave deck={0} />
      <DeckWave deck={1} />
    </div>
    <div class="panels">
      <DeckPanel deck={0} loadButton />
      <DeckPanel deck={1} loadButton />
    </div>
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
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .name {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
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
