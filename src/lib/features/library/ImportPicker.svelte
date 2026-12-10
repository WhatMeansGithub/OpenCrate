<script lang="ts">
  // "Which library?" and an Import button: the DJ libraries found on this
  // computer first, then the ones picked by hand.
  import type { DetectedLibraries } from "$lib/api";
  import type { ImportChoice } from "./importChoice";

  interface Props {
    detected: DetectedLibraries;
    busy: boolean;
    onimport: (choice: ImportChoice) => void;
  }
  let { detected, busy, onimport }: Props = $props();

  const found = $derived(
    (
      [
        ["rekordbox_db", "Rekordbox library", detected.rekordbox_db],
        ["engine_dj", "Engine DJ library", detected.engine_dj],
        ["traktor_nml", "Traktor collection", detected.traktor_nml],
      ] as const
    ).filter(([, , path]) => path),
  );
  const byHand = [
    ["rekordbox_xml", "Rekordbox XML file…"],
    ["traktor_file", "Traktor collection file…"],
    ["engine_folder", "Engine Library folder…"],
  ] as const;

  // The first library found, until the user picks another.
  let picked: ImportChoice | null = $state(null);
  const choice: ImportChoice = $derived(picked ?? found[0]?.[0] ?? "rekordbox_xml");
</script>

<div class="import">
  <select aria-label="Library to import" value={choice} onchange={(e) => (picked = e.currentTarget.value as ImportChoice)}>
    {#each found as [id, label, path] (id)}
      <option value={id} title={path}>{label}</option>
    {/each}
    {#each byHand as [id, label] (id)}
      <option value={id}>{label}</option>
    {/each}
  </select>
  <button class="primary compact" onclick={() => onimport(choice)} disabled={busy}>Import</button>
</div>

<style>
  .import {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  select {
    width: 200px;
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 3px 8px;
    font: inherit;
    font-size: 12px;
  }
</style>
