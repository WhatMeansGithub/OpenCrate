<script lang="ts">
  // The Sync screen: library → library, or a USB stick. (Cue and grid
  // edits made in the player are saved into the libraries on their own.)
  import type { TabProps } from "$lib/features/types";
  import SyncView from "./SyncView.svelte";
  import StickExport from "./StickExport.svelte";
  let { ctx, section }: TabProps = $props();

  let mode: "libraries" | "stick" = $state("libraries");
  // Another screen asked for a section (e.g. the deck's EDITED menu).
  $effect(() => {
    if (section === "libraries" || section === "stick") mode = section;
  });
</script>

<div class="tab">
  <div class="modes"><div class="subnav" role="tablist" aria-label="What to sync">
    <button role="tab" aria-selected={mode === "libraries"} class:on={mode === "libraries"} onclick={() => (mode = "libraries")}>
      Libraries
    </button>
    <button role="tab" aria-selected={mode === "stick"} class:on={mode === "stick"} onclick={() => (mode = "stick")}>
      USB stick
    </button>
  </div></div>
  <div class="body">
    {#if mode === "stick"}
      <StickExport />
    {:else}
      <SyncView onshowbackups={() => ctx.show("backups")} onsynced={ctx.refreshLibraries} />
    {/if}
  </div>
</div>

<style>
  .tab {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .modes {
    display: flex;
    gap: 4px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
    font-size: 13px;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-rows: minmax(0, 1fr);
  }
</style>
