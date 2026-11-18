<script lang="ts">
  // Backups: library backups and tag changes, each with restore / undo.
  import type { TabProps } from "$lib/features/types";
  import BackupsView from "./BackupsView.svelte";
  import TagChanges from "./TagChanges.svelte";
  import { backupBytes, formatBytes, historySizes, listBackups } from "./api";
  import { onMount } from "svelte";

  let { ctx, section = "libraries" }: TabProps = $props();
  let libBytes: number | null = $state(null);
  let undoBytes: number | null = $state(null);
  onMount(async () => {
    try {
      libBytes = (await listBackups()).reduce((n, b) => n + backupBytes(b), 0);
      undoBytes = (await historySizes()).reduce((n, x) => n + x.bytes, 0);
    } catch {
      // the summary is optional
    }
  });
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
    {#if libBytes !== null || undoBytes !== null}
      <span class="usage">
        Library backups {libBytes === null ? "…" : formatBytes(libBytes)} · Undo records {undoBytes === null ? "…" : formatBytes(undoBytes)}
      </span>
    {/if}
  </div>
  <div class="sub">
    {#if open === "tags"}
      <TagChanges onchanged={ctx.refreshLibraries} onsized={(b) => (undoBytes = b)} />
    {:else}
      <BackupsView onrestored={ctx.refreshLibraries} onsized={(b) => (libBytes = b)} />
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
    align-items: center;
    justify-content: space-between;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  .usage {
    color: var(--muted);
    font-size: 12px;
  }
  .sub {
    flex: 1;
    min-height: 0;
  }
</style>
