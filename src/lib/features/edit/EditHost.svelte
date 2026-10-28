<script lang="ts">
  // Shows the edit dialog when the track menu asks for it. Renders nothing otherwise.
  import { onMount } from "svelte";
  import type { AppContext } from "$lib/features/types";
  import EditDialog from "./EditDialog.svelte";

  // The app hands every panel the open tab and its context.
  let { page: _page, ctx }: { page: string; ctx: AppContext } = $props();

  let trackIds: number[] = $state([]);

  onMount(() => {
    const open = (e: Event) => (trackIds = (e as CustomEvent<{ trackIds: number[] }>).detail.trackIds);
    window.addEventListener("krate:edit-open", open);
    return () => window.removeEventListener("krate:edit-open", open);
  });

  /** Libraries that changed (Rekordbox, Engine DJ) are read again, then the lists. */
  async function saved() {
    await ctx.refreshLibraries();
    window.dispatchEvent(new Event("krate:tracks-changed"));
  }
</script>

{#if trackIds.length}<EditDialog {trackIds} onclose={() => (trackIds = [])} onsaved={saved} />{/if}
