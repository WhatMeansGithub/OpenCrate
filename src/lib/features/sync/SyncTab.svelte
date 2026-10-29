<script lang="ts">
  // The Sync screen: library → library, or a USB stick. (Cue and grid
  // edits made in the player are saved into the libraries on their own.)
  import type { TabProps } from "$lib/features/types";
  import SyncView from "./SyncView.svelte";
  import StickExport from "./StickExport.svelte";
  let { ctx, section }: TabProps = $props();

  /** "libraries", "stick", or the id of a screen another feature adds here. */
  let mode: string = $state("libraries");
  const extra = $derived(ctx.subTabs("sync"));
  // Another screen asked for a section (e.g. the deck's EDITED menu).
  $effect(() => {
    if (section === "libraries" || section === "stick" || extra.some((t) => t.id === section)) mode = section as string;
  });
  const other = $derived(extra.find((t) => t.id === mode));
</script>

<div class="tab">
  <div class="modes"><div class="subnav" role="tablist" aria-label="What to sync">
    <button role="tab" aria-selected={mode === "libraries"} class:on={mode === "libraries"} onclick={() => (mode = "libraries")}>
      Libraries
    </button>
    <button role="tab" aria-selected={mode === "stick"} class:on={mode === "stick"} onclick={() => (mode = "stick")}>
      USB stick
    </button>
    {#each extra as t (t.id)}
      <button role="tab" aria-selected={mode === t.id} class:on={mode === t.id} onclick={() => (mode = t.id)}>{t.label}</button>
    {/each}
  </div></div>
  <div class="body">
    {#if mode === "stick"}
      <StickExport />
    {:else if other}
      <other.component {ctx} />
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
