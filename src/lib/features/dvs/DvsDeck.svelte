<script lang="ts">
  // On a deck's panel while DVS drives it: what the record says, and the mode.
  import { onMount } from "svelte";
  import { dvsSetMode, type DvsMode } from "./api";
  import { STATE_TEXT, dvs, speedText, watchStatus } from "./store.svelte";

  let { deck }: { deck: number } = $props();
  onMount(watchStatus);

  const info = $derived(dvs.status?.decks[deck]);
  const signal = $derived(info?.signal ?? null);
  const problem = $derived(dvs.status?.permission_denied ? "No microphone permission" : (dvs.status?.error ?? info?.problem ?? null));
  const MODES: { id: DvsMode; label: string; hint: string }[] = [
    { id: "absolute", label: "Abs", hint: "Absolute: the deck plays where the needle is" },
    { id: "relative", label: "Rel", hint: "Relative: the deck follows the record's speed and direction only" },
    { id: "internal", label: "Int", hint: "Internal: the record is ignored; the deck keeps its speed and its own play button works" },
  ];
</script>

{#if dvs.enabled && info?.enabled}
  <div class="dvs">
    <span class="dot {signal?.state ?? 'no_signal'}"></span>
    <span class="name">DVS</span>
    {#if problem}
      <span class="text bad" title={problem}>{problem}</span>
    {:else if signal}
      <span class="text">{STATE_TEXT[signal.state]}</span>
      <span class="speed">{signal.state === "no_signal" ? "" : speedText(signal.speed)}</span>
    {:else}
      <span class="text">{dvs.status?.starting ? "Starting…" : "Waiting for input"}</span>
    {/if}
    <div class="subnav modes" role="group" aria-label="DVS mode">
      {#each MODES as m (m.id)}
        <button class:on={signal?.mode === m.id} disabled={!signal} title={m.hint} onclick={() => dvsSetMode(deck, m.id)}>{m.label}</button>
      {/each}
    </div>
  </div>
{/if}

<style>
  .dvs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-width: 0;
    font-size: 12px;
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--muted);
  }
  .dot.position {
    background: var(--ok);
  }
  .dot.speed_only,
  .dot.lead_in,
  .dot.record_end {
    background: #d9a032;
  }
  .dot.internal {
    background: var(--accent);
  }
  .name {
    font-weight: 600;
  }
  .text {
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .text.bad {
    color: var(--danger);
  }
  .speed {
    width: 70px;
    font-variant-numeric: tabular-nums;
  }
  .modes {
    margin-left: auto;
    align-self: center;
  }
</style>
