<script lang="ts">
  // The mark next to a library in the sidebar: a cloud with a checkmark when
  // it is backed up and unchanged; other clouds while it isn't yet.
  import type { Source } from "$lib/api";
  import type { Mark } from "./api";
  import { cloud } from "./state.svelte";

  let { source }: { source: Source } = $props();

  const library = $derived(cloud.status?.libraries.find((l) => l.source_id === source.id));

  const titles: Record<Mark, string> = {
    ok: "Backed up to the cloud",
    waiting: "Changes waiting to be backed up",
    uploading: "Uploading to the cloud",
    not_uploaded: "Not uploaded yet",
  };

  const title = $derived.by(() => {
    if (!library) return "";
    const when =
      library.at === null
        ? ""
        : ` Last backup: ${new Date(library.at * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}.`;
    return `${titles[library.mark]}.${when} ${library.detail}`;
  });
</script>

{#if library}
  <span class="mark {library.mark}" {title} role="img" aria-label={title}>
    <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
      <path d="M7 19h10.5a4.5 4.5 0 0 0 .6-8.96A6 6 0 0 0 6.4 8.6 5.25 5.25 0 0 0 7 19z" />
      {#if library.mark === "ok"}
        <path d="M8.8 13.4l2.3 2.3 4.2-4.4" />
      {:else if library.mark === "waiting"}
        <path d="M8.8 13.8h.01M12 13.8h.01M15.2 13.8h.01" />
      {:else if library.mark === "uploading"}
        <path d="M12 16.5v-5M9.8 13.5l2.2-2.2 2.2 2.2" />
      {:else}
        <path d="M12 10.5v3.5M12 16.4h.01" />
      {/if}
    </svg>
  </span>
{/if}

<style>
  .mark {
    flex: none;
    display: inline-flex;
    padding: 0 2px;
    color: var(--muted);
  }
  .ok {
    color: var(--ok);
  }
  .uploading {
    color: var(--accent);
  }
  .not_uploaded {
    color: var(--warn);
  }
  svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
