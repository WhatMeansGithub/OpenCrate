<script lang="ts">
  // Tidy: Health fixes, Genre and Artist cleanup, and File checks, for one
  // library on this computer.
  import { onMount } from "svelte";
  import { djApps, type AppId, type AppInfo, type SourceSpec, type TrackFix } from "$lib/api";
  import LibraryPicker from "$lib/LibraryPicker.svelte";
  import FileCheck from "./FileCheck.svelte";
  import HealthFixes from "./HealthFixes.svelte";
  import ValueCleanup from "./ValueCleanup.svelte";

  type Tab = "health" | "genres" | "artists" | "files";
  let tab: Tab = $state("health");
  let apps: AppInfo[] = $state([]);
  let app: AppId | null = $state(null);
  let path: string | null = $state(null);

  onMount(async () => {
    apps = await djApps();
    app = (apps.find((a) => usable(a) === null && a.detected) ?? apps.find((a) => usable(a) === null))?.id ?? null;
  });

  // XML exports are snapshots that may be older than the files' tags, so
  // fixes based on them could bring back outdated values.
  function usable(a: AppInfo): string | null {
    if (!a.can_read) return "not supported";
    if (a.id === "rekordbox_xml") return "use the Rekordbox library instead: XML exports can be out of date";
    return null;
  }

  // Libraries on external drives (USB sticks) hold exported copies; fixing
  // them makes the stick disagree with its own export and gets overwritten
  // by the next export. Fix the computer's library, then re-export/sync.
  const onExternalDrive = $derived(path !== null && /^\/Volumes\//.test(path));

  const source: SourceSpec | null = $derived(
    app && path && !onExternalDrive ? ({ kind: app, path } as SourceSpec) : null,
  );

  // Applying changes is the next build step.
  const applyDisabled: string | null = "Applying fixes (writing tags + updating Engine DJ, with backups) is the next step being built. For now this is a preview.";
  async function apply(_fixes: TrackFix[], _selected: Set<string>) {}
</script>

<div class="cleanup">
  <header>
    <div class="picker"><LibraryPicker label="Library" {apps} unavailable={usable} bind:app bind:path /></div>
    <nav class="tabs">
      <button class:on={tab === "health"} onclick={() => (tab = "health")}>Health</button>
      <button class:on={tab === "genres"} onclick={() => (tab = "genres")}>Genres</button>
      <button class:on={tab === "artists"} onclick={() => (tab = "artists")}>Artists</button>
      <button class:on={tab === "files"} onclick={() => (tab = "files")}>Files</button>
    </nav>
  </header>

  <div class="body" class:split={tab === "health" && source !== null}>
    {#if onExternalDrive}
      <div class="banner warn">
        <strong>This library is on an external drive.</strong> USB sticks hold exported copies of your music: fixing them
        directly would make the stick disagree with its own export database, and the next export would overwrite the
        fixes anyway. Tidy the library on this computer, then re-export or sync the stick.
      </div>
    {:else if !source}
      <p class="muted">Choose a library above.</p>
    {:else if tab === "health"}
      <HealthFixes {source} onapply={apply} applyLabel="Apply selected" {applyDisabled} />
    {:else if tab === "genres"}
      <ValueCleanup {source} field="genre" noun="genre" onapply={apply} applyLabel="Apply" {applyDisabled} />
    {:else if tab === "artists"}
      <ValueCleanup {source} field="artist" noun="artist" onapply={apply} applyLabel="Apply" {applyDisabled} />
    {:else}
      <FileCheck {source} />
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
    min-height: 0;
    overflow-y: auto;
    padding: 16px 20px;
  }
  /* Health manages its own two scrolling columns. */
  .body.split {
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  .body.split > :global(*) {
    flex: 1;
    min-height: 0;
  }
  .muted {
    color: var(--muted);
  }
  .banner.warn {
    background: #3a3117;
    border: 1px solid #7a6530;
    color: #f5e6b8;
    padding: 10px 14px;
    border-radius: 8px;
    font-size: 13px;
    line-height: 1.5;
    max-width: 760px;
  }
</style>
