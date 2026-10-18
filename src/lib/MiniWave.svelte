<script lang="ts">
  // A faint overview waveform drawn behind a track's title. `values` are
  // 0-255 (from the DJ app's own analysis); the shape is mirrored around
  // the middle and stretched to the cell.
  interface Props {
    values: number[];
  }
  let { values }: Props = $props();

  const path = $derived.by(() => {
    if (values.length === 0) return "";
    const n = values.length;
    const top = values.map((v, i) => `${i},${50 - (v / 255) * 46}`);
    const bottom = values.map((v, i) => `${n - 1 - i},${50 + (values[n - 1 - i] / 255) * 46}`);
    return `M${top.join("L")}L${bottom.join("L")}Z`;
  });
</script>

{#if path}
  <svg class="wave" viewBox="0 0 {values.length - 1} 100" preserveAspectRatio="none" aria-hidden="true">
    <path d={path} />
  </svg>
{/if}

<style>
  .wave {
    position: absolute;
    inset: 3px 4px;
    width: calc(100% - 8px);
    height: calc(100% - 6px);
    pointer-events: none;
  }
  path {
    fill: var(--accent);
    opacity: 0.2;
  }
</style>
