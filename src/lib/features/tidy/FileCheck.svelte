<script lang="ts">
  // Health: check every audio file (read-only), then browse issues by type.
  import { isCancelled, trackRead } from "$lib/status.svelte";
  import { onDestroy } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { type SourceSpec } from "$lib/api";
import { healthCheck, type HealthReport } from "$lib/features/tidy/api";
  import HealthReportView from "./HealthReportView.svelte";

  interface Props {
    /** null = OpenCrate's own library; these views only show once a library is chosen. */
    source: SourceSpec | null;
  }
  let { source }: Props = $props();

  let report: HealthReport | null = $state(null);
  let running = $state(false);
  let progress = $state({ done: 0, total: 0 });
  let error = $state("");

  let unlisten: UnlistenFn | null = null;
  listen<{ done: number; total: number }>("health-progress", (e) => (progress = e.payload)).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  $effect(() => {
    void source;
    report = null;
  });

  async function run() {
    running = true;
    error = "";
    progress = { done: 0, total: 0 };
    try {
      report = await trackRead("Checking audio files…", healthCheck(source));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      running = false;
    }
  }

</script>

<div class="health">
  <div class="top">
    <button class="primary" onclick={run} disabled={running}>{report ? "Check again" : "Check all files"}</button>
    {#if running}
      <span class="muted">Checking {progress.done.toLocaleString()} / {progress.total.toLocaleString()} files…</span>
    {:else if report}
      <span class="muted">{report.scanned.toLocaleString()} tracks checked · {report.tracks.length.toLocaleString()} with something to report</span>
    {:else}
      <span class="muted">Reads every audio file (nothing is changed) and reports problems that break tracks on players or USB sticks.</span>
    {/if}
  </div>
  {#if error}<p class="banner error">{error}</p>{/if}

  {#if report}<HealthReportView {report} />{/if}
</div>

<style>
  .health {
    font-size: 13px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 14px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    cursor: pointer;
    flex: none;
  }
  .primary:disabled {
    opacity: 0.6;
  }
  .muted {
    color: var(--muted);
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 6px;
  }
</style>
