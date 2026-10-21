<script lang="ts">
  // Backups: library backups and tag changes, each with restore / undo.
  import type { TabProps } from "$lib/features/types";
  import BackupsView from "./BackupsView.svelte";
  import TagChanges from "./TagChanges.svelte";

  let { ctx, section = "libraries" }: TabProps = $props();
  let open = $state<string>("libraries");
  $effect(() => {
    open = section;
  });
</script>

<div class="backups">
  <div class="subtabs">
    <nav class="subnav">
      <button class:on={open === "libraries"} onclick={() => (open = "libraries")}>Libraries</button>
      <button class:on={open === "tags"} onclick={() => (open = "tags")}>Tag changes</button>
    </nav>
  </div>
  <div class="sub">
    {#if open === "tags"}
      <TagChanges onchanged={ctx.refreshLibraries} />
    {:else}
      <BackupsView onrestored={ctx.refreshLibraries} />
    {/if}
  </div>
</div>

<style>
  .backups {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .subtabs {
    display: flex;
    gap: 2px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .sub {
    flex: 1;
    min-height: 0;
  }
</style>
