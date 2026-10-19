<script lang="ts">
  // Battery in the window's corner: a small battery with its charge,
  // a bolt while charging, a plug when on the adapter but not charging,
  // and the time left. Hidden on computers without a battery.
  import { onMount } from "svelte";
  import { power, watchPower } from "$lib/power.svelte";

  onMount(watchPower);

  const low = $derived(!power.plugged_in && power.percent <= 20);
  function duration(min: number): string {
    const h = Math.floor(min / 60);
    return h ? `${h}:${String(min % 60).padStart(2, "0")}` : `${min} min`;
  }
  const detail = $derived(
    power.charging
      ? power.minutes_left
        ? `${duration(power.minutes_left)} to full`
        : "Charging"
      : power.plugged_in
        ? "Plugged in"
        : power.minutes_left
          ? `${duration(power.minutes_left)} left`
          : "On battery",
  );
  // The fill inside the battery body (x 3..21 of the icon).
  const fill = $derived(Math.max(1.5, (Math.min(100, power.percent) / 100) * 17));
</script>

{#if power.has_battery}
  <div
    class="battery"
    class:low
    class:charging={power.charging}
    class:ac={power.plugged_in}
    title="{power.percent}% · {detail}"
    aria-label="Battery {power.percent}%, {detail}"
  >
    <svg viewBox="0 0 26 14" width="26" height="14" aria-hidden="true">
      <rect class="body" x="1" y="1" width="21" height="12" rx="3" />
      <rect class="cap" x="23" y="4.5" width="2" height="5" rx="1" />
      <rect class="level" x="3" y="3" width={fill} height="8" rx="1.5" />
      {#if power.charging}
        <path class="bolt" d="M13.2 1.8 L8.6 7.6 H11.6 L10.6 12.2 L15.2 6.4 H12.2 Z" />
      {:else if power.plugged_in}
        <path class="plug" d="M9.5 4.5 V6.5 M14.5 4.5 V6.5 M8.5 6.5 H15.5 V8 A3.5 3 0 0 1 8.5 8 Z M12 10.5 V12" />
      {/if}
    </svg>
    <span class="pct">{power.percent}%</span>
    <span class="detail">{detail}</span>
  </div>
{/if}

<style>
  .battery {
    display: flex;
    align-items: center;
    gap: 7px;
    flex: none;
    height: 30px;
    padding: 0 10px;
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
  .bolt {
    fill: var(--text);
    stroke: var(--bg);
    stroke-width: 0.9;
    stroke-linejoin: round;
  }
  .plug {
    fill: var(--bg);
    stroke: var(--text);
    stroke-width: 1.1;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .pct {
    font-weight: 600;
  }
  .detail {
    color: var(--muted);
    font-size: 11px;
  }
  /* Narrow windows: the icon and percentage are enough. */
  @media (max-width: 1100px) {
    .detail {
      display: none;
    }
  }
</style>
