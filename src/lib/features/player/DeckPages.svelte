<script lang="ts">
  // A narrow deck (two or four decks in a small window) shows its tools a
  // page at a time.
  interface Props {
    page: "tempo" | "cues";
  }
  let { page = $bindable() }: Props = $props();
</script>

<div class="subnav small pages" role="group" aria-label="Deck tools">
  <button class:on={page === "tempo"} onclick={() => (page = "tempo")} title="Pitch bend, tempo, Master Tempo and key">Tempo</button>
  <button class:on={page === "cues"} onclick={() => (page = "cues")} title="Memory cues, loops, quantize, beatgrid and the cue list">Loops</button>
</div>

<style>
  .pages {
    align-self: center;
  }
</style>
