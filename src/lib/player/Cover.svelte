<script lang="ts">
  // A deck's album art: a small square next to the title; hovering shows it
  // bigger above (it never covers controls you'd click: the preview ignores
  // the mouse and disappears as soon as the pointer leaves).
  interface Props {
    url: string | null;
    size?: number;
  }
  let { url, size = 22 }: Props = $props();
</script>

{#if url}
  <span class="cover" style:--size="{size}px">
    <img src={url} alt="Album art" draggable="false" />
    <img class="big" src={url} alt="" aria-hidden="true" draggable="false" />
  </span>
{/if}

<style>
  .cover {
    position: relative;
    flex: none;
    width: var(--size);
    height: var(--size);
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    border-radius: 3px;
  }
  .big {
    position: absolute;
    left: 0;
    bottom: calc(100% + 6px);
    width: 180px;
    height: 180px;
    border-radius: 6px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.45);
    pointer-events: none;
    opacity: 0;
    transform: translateY(4px);
    transition:
      opacity 0.12s,
      transform 0.12s;
    z-index: 20;
  }
  .cover:hover .big {
    opacity: 1;
    transform: none;
  }
</style>
