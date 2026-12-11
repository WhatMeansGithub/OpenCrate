<script lang="ts">
  // The switch beside a narrow deck's tools (two or four decks): which page
  // of them shows.
  interface Props {
    page: "tempo" | "cues";
    tiny?: boolean;
  }
  let { page = $bindable(), tiny = false }: Props = $props();
</script>

<div class="subnav small pages" class:tiny role="group" aria-label="Deck tools">
  <button class:on={page === "tempo"} onclick={() => (page = "tempo")} title="Pitch bend, tempo, Master Tempo and key">Tempo</button>
  <button class:on={page === "cues"} onclick={() => (page = "cues")} title="Memory cues, loops, quantize, beatgrid and the cue list">Loops</button>
</div>

<style>
  /* One above the other, as tall as the two rows beside it. */
  .pages {
    flex-direction: column;
    align-self: stretch;
    flex: none;
    width: 44px;
    box-sizing: border-box;
  }
  .pages button {
    flex: 1;
    justify-content: center;
    padding-inline: 0;
  }
  .pages.tiny {
    width: 28px;
  }
  .tiny button {
    padding-inline: 0;
    font-size: 8px;
    letter-spacing: 0;
  }
</style>
