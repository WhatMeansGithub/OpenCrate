<script lang="ts">
  // The Sync screen: library → library, or cue / grid edits made in OpenCrate.
  import { onMount } from "svelte";
  import type { TabProps } from "$lib/features/types";
  import { editsList } from "./api";
  import EditsSync from "./EditsSync.svelte";
  import SyncView from "./SyncView.svelte";
  import StickExport from "./StickExport.svelte";
  let { ctx, section }: TabProps = $props();

  let mode: "libraries" | "edits" | "stick" = $state("libraries");
  // Another screen asked for a section (e.g. the deck's EDITED menu).
  $effect(() => {
    if (section === "edits" || section === "libraries" || section === "stick") mode = section;
  });
  let count = $state(0);
  onMount(() => {
    editsList()
      .then((l) => (count = l.length))
      .catch(() => {});
  });
</script>

<div class="tab">
  <div class="modes"><div class="subnav" role="tablist" aria-label="What to sync">
    <button role="tab" aria-selected={mode === "libraries"} class:on={mode === "libraries"} onclick={() => (mode = "libraries")}>
      Libraries
    </button>
    <button role="tab" aria-selected={mode === "edits"} class:on={mode === "edits"} onclick={() => (mode = "edits")}>
      Cue & grid edits{#if count}<span class="n">{count}</span>{/if}
    </button>
    <button role="tab" aria-selected={mode === "stick"} class:on={mode === "stick"} onclick={() => (mode = "stick")}>
      USB stick
    </button>
  </div></div>
  <div class="body">
    {#if mode === "stick"}
      <StickExport />
    {:else if mode === "edits"}
      <EditsSync onshowbackups={() => ctx.show("backups")} onsynced={ctx.refreshLibraries} bind:count />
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
  .n {
    margin-left: 6px;
    font-size: 11px;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--border);
    color: var(--text);
  }
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-rows: minmax(0, 1fr);
  }
</style>
