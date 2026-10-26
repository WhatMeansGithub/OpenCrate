<script lang="ts">
  // Shows the Versions dialogs when the track menu asks for them. Renders
  // nothing otherwise.
  import { onMount } from "svelte";
  import type { AppContext } from "$lib/features/types";
  import BatchDialog from "./BatchDialog.svelte";
  import MergeDialog from "./MergeDialog.svelte";
  import VersionsDialog from "./VersionsDialog.svelte";

  // The app hands every panel the open tab and its context; not needed here.
  let { page: _page, ctx: _ctx }: { page: string; ctx: AppContext } = $props();

  let trackId: number | null = $state(null);
  /** Several tracks selected: choose for all of them. */
  let batch: number[] = $state([]);
  let merging = $state(false);

  onMount(() => {
    const open = (e: Event) => {
      const d = (e as CustomEvent<{ trackId: number; trackIds: number[] }>).detail;
      if (d.trackIds.length > 1) batch = d.trackIds;
      else trackId = d.trackId;
    };
    const merge = () => (merging = true);
    window.addEventListener("krate:versions-open", open);
    window.addEventListener("krate:merge-open", merge);
    return () => {
      window.removeEventListener("krate:versions-open", open);
      window.removeEventListener("krate:merge-open", merge);
    };
  });
</script>

{#if trackId !== null}<VersionsDialog {trackId} onclose={() => (trackId = null)} />{/if}
{#if batch.length}<BatchDialog trackIds={batch} onclose={() => (batch = [])} />{/if}
{#if merging}<MergeDialog onclose={() => (merging = false)} />{/if}
