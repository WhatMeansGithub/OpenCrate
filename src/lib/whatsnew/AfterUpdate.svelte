<script lang="ts">
  // After OpenCrate was updated: a small banner (never the notes themselves)
  // with "See what's new", which opens the changes from the bundled
  // changelog. Remembers the last version seen in this browser profile; a
  // fresh install shows nothing.
  import { onMount } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { changesFor } from "./changelog";
  import WhatsNew from "./WhatsNew.svelte";

  const KEY = "krate-last-version";
  let updated = $state<{ version: string; notes: string } | null>(null);
  let showNotes = $state(false);

  onMount(async () => {
    try {
      const version = await getVersion();
      let last: string | null = null;
      try {
        last = localStorage.getItem(KEY);
        localStorage.setItem(KEY, version);
      } catch {
        return; // no storage: don't risk showing it every time
      }
      if (last && last !== version) updated = { version, notes: changesFor(version) };
    } catch {
      // Not important enough to report.
    }
  });
</script>

{#if updated}
  <div class="updated" role="status">
    <span><strong>OpenCrate was updated to {updated.version}.</strong></span>
    {#if updated.notes}<button class="link" onclick={() => (showNotes = true)}>See what's new</button>{/if}
    <button class="close" onclick={() => (updated = null)} aria-label="Close" title="Close">×</button>
  </div>
  {#if showNotes}
    <WhatsNew version={updated.version} notes={updated.notes} onclose={() => (showNotes = false)} />
  {/if}
{/if}

<style>
  .updated {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 16px;
    background: var(--accent-bg);
    border-bottom: 1px solid var(--border);
    font-size: 13px;
    flex: none;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--text);
    text-decoration: underline;
    font: inherit;
    cursor: pointer;
  }
  .close {
    margin-left: auto;
    background: none;
    border: none;
    color: var(--muted);
    font-size: 16px;
    cursor: pointer;
  }
</style>
