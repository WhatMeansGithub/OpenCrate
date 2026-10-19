<script lang="ts">
  // Once after Krate was updated: show what's new in this version (from the
  // bundled changelog). Remembers the last version seen in this browser
  // profile; a fresh install shows nothing.
  import { onMount } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { changesFor } from "./changelog";
  import WhatsNew from "./WhatsNew.svelte";

  const KEY = "krate-last-version";
  let show = $state<{ version: string; notes: string } | null>(null);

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
      const notes = changesFor(version);
      if (last && last !== version && notes) show = { version, notes };
    } catch {
      // Not important enough to report.
    }
  });
</script>

{#if show}
  <WhatsNew version={show.version} notes={show.notes} title="Krate was updated to {show.version}" onclose={() => (show = null)} />
{/if}
