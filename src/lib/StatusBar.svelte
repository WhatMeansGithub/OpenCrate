<script lang="ts">
  // Bottom status bar: what OpenCrate is doing, and whether it may write to
  // each DJ app's library right now (never while that app is open).
  import { onDestroy, onMount } from "svelte";
  import { getSettings, runningApps, type RunningApps } from "$lib/api";
  import { activity } from "$lib/status.svelte";

  interface Props {
    /** A DJ app was just closed: its library may have changed. */
    onappclosed?: () => void;
  }
  let { onappclosed }: Props = $props();

  let apps: RunningApps | null = $state(null);
  let writeRekordbox = $state(true);
  let timer: ReturnType<typeof setInterval> | undefined;

  async function poll() {
    try {
      const now = await runningApps();
      const rekordbox = apps !== null && apps.rekordbox && !now.rekordbox;
      const engine = apps !== null && apps.engine && !now.engine;
      apps = now;
      if (rekordbox || engine) {
        onappclosed?.();
        // For features (e.g. automatic sync); see features/sync/feature.ts.
        window.dispatchEvent(new CustomEvent("krate:app-closed", { detail: { rekordbox, engine } }));
      }
      writeRekordbox = (await getSettings()).write_rekordbox_db;
    } catch {
      // Keep the last known state.
    }
  }
  onMount(() => {
    poll();
    timer = setInterval(poll, 3000);
    window.addEventListener("focus", poll);
  });
  onDestroy(() => {
    clearInterval(timer);
    window.removeEventListener("focus", poll);
  });

  // The most useful sentence when OpenCrate is idle.
  const hint = $derived.by(() => {
    if (!apps) return "";
    const open = [apps.rekordbox && "Rekordbox", apps.engine && "Engine DJ"].filter(Boolean) as string[];
    if (open.length === 0) return "Ready.";
    return `${open.join(" and ")} ${open.length === 1 ? "is" : "are"} open, so OpenCrate only reads ${open.length === 1 ? "its library" : "their libraries"}. Quit ${open.length === 1 ? "it" : "them"} before applying fixes, syncing or restoring.`;
  });
</script>

<footer class="status-bar">
  <div class="left">
    {#if activity.text}
      {#if activity.cancel}
        <button class="stop" onclick={() => activity.cancel?.()} title="Stop" aria-label="Stop">✕</button>
      {/if}
      {#if activity.progress !== null}
        <span class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(activity.progress * 100)}>
          <span class="fill" style:width="{activity.progress * 100}%"></span>
        </span>
        <span class="pct">{Math.round(activity.progress * 100)}%</span>
      {:else}
        <span class="spinner" aria-hidden="true"></span>
      {/if}
      <span class="text">{activity.text}</span>
    {:else}
      <span class:warn={apps?.rekordbox || apps?.engine}>{hint}</span>
    {/if}
  </div>
  {#if apps}
    <div class="chips">
      {#if apps.rekordbox}
        <span class="chip warn" title="OpenCrate won't change Rekordbox's library while Rekordbox is open. Quit Rekordbox before applying Tidy fixes, syncing to it or restoring a backup.">
          <span class="dot"></span>Rekordbox open · read-only
        </span>
      {:else if writeRekordbox}
        <span class="chip ok" title="Rekordbox is closed. Tidy writes changes into its library (after a backup). Keep it closed until OpenCrate is done.">
          <span class="dot"></span>Rekordbox closed · writable
        </span>
      {:else}
        <span class="chip" title="Writing into Rekordbox's library is turned off in Settings. Tidy changes only the audio files; use Reload Tag in Rekordbox.">
          <span class="dot"></span>Rekordbox · files only
        </span>
      {/if}
      {#if apps.engine}
        <span class="chip warn" title="OpenCrate won't change Engine DJ's library while Engine DJ is open. Quit it before applying fixes, syncing or restoring.">
          <span class="dot"></span>Engine DJ open · read-only
        </span>
      {:else}
        <span class="chip ok" title="Engine DJ is closed. OpenCrate can sync to it and keep it in step with Tidy (after a backup).">
          <span class="dot"></span>Engine DJ closed · writable
        </span>
      {/if}
    </div>
  {/if}
</footer>

<style>
  .status-bar {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    height: 26px;
    padding: 0 12px;
    border-top: 1px solid var(--border);
    background: var(--header-bg);
    font-size: 12px;
    color: var(--muted);
    flex: none;
  }
  .left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .left .warn {
    color: var(--warn);
  }
  .chips {
    display: flex;
    gap: 6px;
    flex: none;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 1px 8px;
    border-radius: 4px;
    border: 1px solid var(--border);
    cursor: default;
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--muted);
  }
  .chip.ok .dot {
    background: var(--ok);
  }
  .chip.warn {
    color: var(--warn-text);
    background: var(--warn-bg);
    border-color: var(--warn-border);
  }
  .chip.warn .dot {
    background: var(--warn);
  }
  /* Always first on the left, so it doesn't move with the text. */
  .stop {
    flex: none;
    width: 22px;
    height: 18px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
    color: var(--text);
    cursor: pointer;
    font-size: 11px;
    line-height: 1;
  }
  .stop:hover {
    border-color: var(--accent);
    background: var(--accent-bg);
  }
  .bar {
    flex: none;
    width: 120px;
    height: 8px;
    border-radius: 4px;
    background: var(--border);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.2s ease;
  }
  .pct {
    flex: none;
    min-width: 3ch;
    font-variant-numeric: tabular-nums;
    color: var(--text);
  }
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .spinner {
    width: 10px;
    height: 10px;
    border: 2px solid var(--border);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
