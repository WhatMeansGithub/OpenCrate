<script lang="ts">
  // The player area at the bottom of the window: one compact deck, one
  // full deck, or two full decks. The choice is saved in Settings.
  import { onMount } from "svelte";
  import { getSettings, setSettings, type PlayerLayout } from "$lib/api";
  import Deck from "./Deck.svelte";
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
    ["double", "2 decks", "Two decks for mixing"],
  ];
</script>

<div class="player">
  <div class="bar">
    <div class="segmented" role="group" aria-label="Player layout">
      {#each layouts as [id, name, hint] (id)}
        <button class:on={view.layout === id} onclick={() => setLayout(id)} title={hint}>{name}</button>
      {/each}
    </div>
  </div>
  {#if view.layout === "simple"}
    <Deck deck={0} variant="simple" />
  {:else if view.layout === "single"}
    <Deck deck={0} />
  {:else}
    <Deck deck={0} loadButton half />
    <Deck deck={1} loadButton half />
  {/if}
</div>

<style>
  .player {
    flex: none;
    border-top: 1px solid var(--border);
    background: var(--panel);
  }
  .bar {
    display: flex;
    justify-content: flex-end;
    padding: 4px 12px 0;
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
    padding: 2px 8px;
    border-radius: 4px;
    cursor: pointer;
  }
  .segmented button.on {
    background: var(--accent-bg);
    color: var(--text);
  }
</style>
