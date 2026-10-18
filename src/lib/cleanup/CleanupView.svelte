<script lang="ts">
  // Cleanup: Smart Fixes, Genre and Artist cleanup, and Health, for one
  // chosen library.
  import { onMount } from "svelte";
  import { djApps, type AppId, type AppInfo, type SourceSpec, type TrackFix } from "$lib/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import HealthView from "./HealthView.svelte";
  import SmartFixes from "./SmartFixes.svelte";
  import ValueCleanup from "./ValueCleanup.svelte";

  type Tab = "fixes" | "genres" | "artists" | "health";
  let tab: Tab = $state("fixes");
  let apps: AppInfo[] = $state([]);
  let app: AppId | null = $state(null);
  let path: string | null = $state(null);

  onMount(async () => {
    apps = await djApps();
    app = (apps.find((a) => a.can_read && a.detected) ?? apps.find((a) => a.can_read))?.id ?? null;
  });

  const source: SourceSpec | null = $derived(app && path ? ({ kind: app, path } as SourceSpec) : null);

  // Applying changes is the next build step.
  const applyDisabled: string | null = "Applying fixes (writing tags + updating Engine DJ, with backups) is the next step being built. For now this is a preview.";
  async function apply(_fixes: TrackFix[], _selected: Set<string>) {}
</script>

<div class="cleanup">
  <header>
    <div class="picker"><LibraryPicker label="Library" {apps} unavailable={(a) => (a.can_read ? null : "not supported")} bind:app bind:path /></div>
    <nav class="tabs">
      <button class:on={tab === "fixes"} onclick={() => (tab = "fixes")}>Smart Fixes</button>
      <button class:on={tab === "genres"} onclick={() => (tab = "genres")}>Genres</button>
      <button class:on={tab === "artists"} onclick={() => (tab = "artists")}>Artists</button>
      <button class:on={tab === "health"} onclick={() => (tab = "health")}>Health</button>
    </nav>
  </header>

  <div class="body">
    {#if !source}
      <p class="muted">Choose a library above.</p>
    {:else if tab === "fixes"}
      <SmartFixes {source} onapply={apply} applyLabel="Apply selected" {applyDisabled} />
    {:else if tab === "genres"}
      <ValueCleanup {source} field="genre" noun="genre" onapply={apply} applyLabel="Apply" {applyDisabled} />
    {:else if tab === "artists"}
      <ValueCleanup {source} field="artist" noun="artist" onapply={apply} applyLabel="Apply" {applyDisabled} />
    {:else}
      <HealthView {source} />
    {/if}
  </div>
</div>

<style>
  .cleanup {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  header {
    display: flex;
    align-items: flex-start;
    gap: 24px;
    padding: 14px 20px 6px;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
    font-size: 13px;
  }
  .picker {
    width: 460px;
    flex: none;
  }
  .tabs {
    display: flex;
    gap: 2px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 2px;
  }
  .tabs button {
    background: none;
    border: none;
    color: var(--muted);
    font: inherit;
    padding: 4px 12px;
    border-radius: 5px;
    cursor: pointer;
  }
  .tabs button.on {
    background: var(--accent-bg);
    color: var(--text);
  }
  .body {
    flex: 1;
    overflow-y: auto;
    padding: 16px 20px;
  }
  .muted {
    color: var(--muted);
  }
</style>
