<script lang="ts">
  // Settings → Sync: how a change made in both libraries since the last
  // sync is settled, per kind of data.
  import { onMount } from "svelte";
  import { syncRulesGet, syncRulesSet, type SyncRule, type SyncRules } from "$lib/features/sync/api";
  import type { SyncGroup } from "$lib/api";
  import type { SettingsPageProps } from "$lib/features/types";

  // The rules have their own commands; the shared settings aren't used.
  let {}: SettingsPageProps = $props();

  let rules: SyncRules | null = $state(null);
  let error = $state("");

  const groups: { id: SyncGroup; name: string }[] = [
    { id: "tags", name: "Track info (title, artist, album, …)" },
    { id: "rating", name: "Rating" },
    { id: "cues", name: "Cues" },
    { id: "loops", name: "Loops" },
    { id: "grid", name: "Beatgrid" },
  ];
  const choices: { id: SyncRule; name: string; only?: SyncGroup[] }[] = [
    { id: "newest", name: "Newest change wins (recommended)" },
    { id: "ask", name: "Ask me" },
    { id: "source", name: "The library I sync from wins" },
    { id: "target", name: "The library I sync into wins" },
    { id: "combine", name: "Keep both (add to free slots)", only: ["cues", "loops"] },
  ];

  onMount(async () => {
    try {
      rules = await syncRulesGet();
    } catch (e) {
      error = String(e);
    }
  });

  async function set(group: SyncGroup, rule: SyncRule) {
    if (!rules) return;
    const next = { ...rules, [group]: rule };
    try {
      await syncRulesSet(next);
      rules = next;
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>When something changed in both libraries</h3>
<section>
  <p class="desc first">
    Krate remembers what each library held after the last sync. If a track's info, cues or grid changed in both since
    then, this decides which version is kept. “Newest” (the default) uses the time each app last edited the track; when that's
    unknown, Krate asks.
  </p>
  {#if error}<p class="desc">{error}</p>{/if}
  {#if rules}
    {#each groups as g (g.id)}
      <label class="row">
        <span>{g.name}</span>
        <select value={rules[g.id]} onchange={(e) => set(g.id, e.currentTarget.value as SyncRule)}>
          {#each choices.filter((c) => !c.only || c.only.includes(g.id)) as c (c.id)}
            <option value={c.id}>{c.name}</option>
          {/each}
        </select>
      </label>
    {/each}
  {/if}
</section>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin: 8px 0;
  }
</style>
