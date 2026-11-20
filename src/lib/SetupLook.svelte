<script lang="ts">
  // Setup step: the size of the track list (the same setting as Settings →
  // Appearance → Track list size). Everything else about the look stays in Settings.
  import type { SetupStepProps } from "$lib/features/types";
  import { ROW_DEFAULT, ROW_MAX, ROW_MIN } from "$lib/features/library/rows";
  import { ui } from "$lib/ui.svelte";
  import RowPreview from "./RowPreview.svelte";

  let { settings, save }: SetupStepProps = $props();

  function setRows(h: number) {
    ui.rowHeight = h;
    save({ ...settings, row_height: h });
  }
</script>

<section>
  <div class="sizer">
    <span class="desc">Smaller</span>
    <input
      type="range"
      min={ROW_MIN}
      max={ROW_MAX}
      step="1"
      value={settings.row_height ?? ROW_DEFAULT}
      oninput={(e) => (ui.rowHeight = +e.currentTarget.value)}
      onchange={(e) => setRows(+e.currentTarget.value)}
      aria-label="Track list row height"
    />
    <span class="desc">Larger</span>
  </div>
  <RowPreview height={ui.rowHeight} />
  <p class="desc">{ui.rowHeight} px per track. This sets the size of the text and rows in the track list. Theme, waveforms and the rest of the look are in Settings → Appearance.</p>
</section>

<style>
  .sizer {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .sizer input {
    flex: 1;
  }
</style>
