<script lang="ts">
  // A few sample tracks drawn at a row height, so the size choice can be
  // judged at once. Styles: `.preview` / `.prow` in settings.css (the
  // parent must sit inside `.settings-content`).
  import { SAMPLE_ROWS, rowVars } from "$lib/features/library/rows";
  import { ui } from "$lib/ui.svelte";

  let { height }: { height: number } = $props();
</script>

<div class="preview" style={rowVars(height)} aria-hidden="true">
  {#each SAMPLE_ROWS as r, i (r.title)}
    <div class="prow" class:odd={i % 2 === 1}>
      <span class="part" style={ui.showArtwork ? `background: hsl(${r.hue} 45% 45%)` : "width: 0"}></span>
      <span class="ptitle">{r.title}</span>
      <span class="pmuted">{r.artist}</span>
      <span class="pnum">{r.bpm}</span>
      <span class="pnum">{r.key}</span>
      <span class="pnum">{r.time}</span>
    </div>
  {/each}
</div>
