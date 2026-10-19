<script lang="ts">
  // Battery in the window's corner: the battery with its charge, a bolt
  // (charging) or plug (on the adapter, not charging) beside it, the
  // percentage, and the time left: until empty on battery, until full
  // while charging. Hidden on computers without a battery.
  import { onMount } from "svelte";
  import { power, watchPower } from "$lib/power.svelte";

  onMount(watchPower);

  const low = $derived(!power.plugged_in && power.percent <= 20);
  function duration(min: number): string {
    const h = Math.floor(min / 60);
    return h ? `${h}:${String(min % 60).padStart(2, "0")}` : `${min} min`;
  }
  const time = $derived(
    power.charged
      ? "Fully charged"
      : power.charging
        ? power.minutes_left
          ? `${duration(power.minutes_left)} until full`
          : "Calculating…"
        : power.plugged_in
          ? // On the adapter but not charging: macOS holds the charge
            // (e.g. at 80 %) to protect the battery.
            "Charging on hold"
          : power.minutes_left
            ? `${duration(power.minutes_left)} left`
            : "Calculating…",
  );
  const state = $derived(power.charging ? "charging" : power.plugged_in ? "on the power adapter" : "on battery");
  // The fill inside the battery body (x 3..21 of the icon).
  const fill = $derived(Math.max(1.5, (Math.min(100, power.percent) / 100) * 17));
</script>

{#if power.has_battery}
  <div
    class="battery"
    class:low
    class:charging={power.charging}
    title="{power.percent}%, {state} · {time}"
    aria-label="Battery {power.percent}%, {state}, {time}"
  >
    {#if power.charging}
      <svg class="glyph bolt" viewBox="0 0 10 14" width="10" height="14" aria-hidden="true">
        <path d="M6.2 0.5 L0.8 8 H4.4 L3.6 13.5 L9.2 6 H5.6 Z" />
      </svg>
    {:else if power.plugged_in}
      <svg class="glyph plug" viewBox="0 0 12 14" width="12" height="14" aria-hidden="true">
        <path d="M3.5 1 V4.5 M8.5 1 V4.5 M1.5 4.5 H10.5 V6.5 A4.5 4.5 0 0 1 1.5 6.5 Z M6 11 V13.5" />
      </svg>
    {/if}
    <svg viewBox="0 0 26 14" width="26" height="14" aria-hidden="true">
      <rect class="body" x="1" y="1" width="21" height="12" rx="3" />
      <rect class="cap" x="23" y="4.5" width="2" height="5" rx="1" />
      <rect class="level" x="3" y="3" width={fill} height="8" rx="1.5" />
    </svg>
    <span class="pct">{power.percent}%</span>
    <span class="time">{time}</span>
  </div>
{/if}

<style>
  .battery {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
    height: 30px;
    padding: 0 11px 0 10px;
    border: 1px solid var(--border);
    border-radius: 15px;
    background: color-mix(in srgb, var(--text) 4%, var(--bg));
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text);
    white-space: nowrap;
  }
  .body {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.4;
    opacity: 0.55;
  }
  .cap {
    fill: currentColor;
    opacity: 0.55;
  }
  .level {
    fill: currentColor;
  }
  .charging .level {
    fill: var(--ok);
  }
  .low .level {
    fill: var(--danger);
  }
  .low .pct {
    color: var(--danger);
  }
  .glyph {
    flex: none;
  }
  .bolt path {
    fill: var(--ok);
  }
  .plug path {
    fill: none;
    stroke: var(--text);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .pct {
    font-weight: 600;
  }
  .time {
    color: var(--muted);
    font-size: 11px;
    margin-left: 2px;
  }
  /* Narrow windows: the icon and percentage are enough. */
  @media (max-width: 1100px) {
    .time {
      display: none;
    }
  }
</style>
