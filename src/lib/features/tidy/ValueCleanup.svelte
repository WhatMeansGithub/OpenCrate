<script lang="ts">
  // Genre / Artist cleanup: every value with its track count. Select one or
  // more, type the new name (empty = remove), preview, apply.
  import { isCancelled, trackRead } from "$lib/status.svelte";
  import { type Field, type SourceSpec } from "$lib/api";
import { cleanupRename, cleanupValues, type TrackFix, type ValueCount } from "$lib/features/tidy/api";
  import ChangePreview from "./ChangePreview.svelte";

  interface Props {
    /** null = OpenCrate's own library; these views only show once a library is chosen. */
    source: SourceSpec | null;
    field: Field;
    noun: string;
    onapply: (fixes: TrackFix[], selected: Set<string>, label: string) => Promise<void>;
    applyLabel: string;
    applyDisabled: string | null;
  }
  let { source, field, noun, onapply, applyLabel, applyDisabled }: Props = $props();

  let values: ValueCount[] = $state([]);
  let loading = $state(true);
  let error = $state("");
  let filter = $state("");
  let picked: Set<string> = $state(new Set());
  let newName = $state("");
  let fixes: TrackFix[] | null = $state(null);
  let selected: Set<string> = $state(new Set());
  let applying = $state(false);

  async function load() {
    loading = true;
    error = "";
    try {
      values = await trackRead("Reading library…", cleanupValues(source, field));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      loading = false;
    }
  }
  $effect(() => {
    void [source, field];
    picked = new Set();
    fixes = null;
    newName = "";
    load();
  });

  const shown = $derived(
    filter.trim() ? values.filter((v) => v.value.toLowerCase().includes(filter.trim().toLowerCase())) : values,
  );
  // Artists are grouped A-Z like Lexicon; genres are a flat list.
  const groups = $derived.by(() => {
    if (field !== "artist") return [["", shown]] as [string, ValueCount[]][];
    const map = new Map<string, ValueCount[]>();
    for (const v of shown) {
      const first = v.value.normalize("NFD")[0]?.toUpperCase() ?? "#";
      const letter = /[A-Z]/.test(first) ? first : "#";
      map.set(letter, [...(map.get(letter) ?? []), v]);
    }
    return [...map.entries()].sort(([a], [b]) => (a === "#" ? -1 : b === "#" ? 1 : a.localeCompare(b)));
  });

  function togglePick(v: string) {
    const next = new Set(picked);
    if (next.has(v)) next.delete(v);
    else next.add(v);
    picked = next;
    fixes = null;
    // Suggest the most-used picked value as the new name.
    if (next.size > 0 && !newName) {
      newName = values.filter((x) => next.has(x.value)).sort((a, b) => b.count - a.count)[0]?.value ?? "";
    }
  }

  async function preview() {
    error = "";
    try {
      fixes = await cleanupRename(source, field, [...picked], newName);
      selected = new Set(fixes.flatMap((f) => f.changes.map((c) => `${f.location}\u0000${c.field}`)));
    } catch (e) {
      error = String(e);
    }
  }

  async function apply() {
    if (!fixes) return;
    applying = true;
    try {
      const from = [...picked];
      const what = from.length > 3 ? `${from.length} ${noun}s` : from.join(", ");
      await onapply(fixes, selected, `${noun[0].toUpperCase()}${noun.slice(1)}s: ${what} → ${newName.trim() || "(removed)"}`);
      picked = new Set();
      fixes = null;
      newName = "";
      await load();
    } finally {
      applying = false;
    }
  }
</script>

<div class="values">
  <div class="top">
    <input class="filter" type="search" placeholder="Filter {noun}s…" bind:value={filter} />
    <span class="muted">{values.length} {noun}s</span>
  </div>
  {#if loading}
    <p class="muted">Loading…</p>
  {:else if error}
    <p class="banner error">{error}</p>
  {:else}
    {#each groups as [letter, list] (letter)}
      <div class="group">
        {#if letter}<div class="letter">{letter}</div>{/if}
        <div class="chips">
          {#each list as v (v.value)}
            <button class="chip" class:on={picked.has(v.value)} onclick={() => togglePick(v.value)}>
              {v.value} <span class="n">{v.count}</span>
            </button>
          {/each}
        </div>
      </div>
    {/each}
  {/if}
</div>

<div class="bottom">
  {#if picked.size > 0}
    <span class="muted">{picked.size} selected</span>
    <label>
      New {noun}:
      <input bind:value={newName} placeholder="empty = remove the {noun}" oninput={() => (fixes = null)} />
    </label>
    <button class="secondary" onclick={preview}>Preview</button>
    {#if fixes}
      <button class="primary" disabled={selected.size === 0 || applying || applyDisabled !== null} title={applyDisabled ?? ""} onclick={apply}>
        {applying ? "Applying…" : `${applyLabel} (${selected.size})`}
      </button>
    {/if}
  {:else}
    <span class="muted">Select {noun}s to rename or merge them. Leave the new name empty to remove the {noun}.</span>
  {/if}
</div>
{#if fixes}
  <div class="changes">
    {#if applyDisabled}<p class="hint">{applyDisabled}</p>{/if}
    {#if fixes.length === 0}
      <p class="muted">No tracks would change.</p>
    {:else}
      <ChangePreview {fixes} bind:selected />
    {/if}
  </div>
{/if}

<style>
  .values {
    font-size: 13px;
  }
  .top {
    display: flex;
    gap: 12px;
    align-items: center;
    margin-bottom: 10px;
  }
  .filter,
  .bottom input {
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 5px 9px;
    font: inherit;
  }
  .filter {
    width: 260px;
  }
  .group {
    display: grid;
    grid-template-columns: 34px 1fr;
    margin-bottom: 10px;
  }
  .group:has(.letter) {
    border-top: 1px solid var(--border);
    padding-top: 8px;
  }
  .letter {
    font-size: 22px;
    font-weight: 700;
    color: var(--muted);
  }
  .group:not(:has(.letter)) {
    grid-template-columns: 1fr;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    background: var(--panel);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 3px 9px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .chip.on {
    background: var(--accent-bg);
    border-color: var(--accent);
  }
  .n {
    color: var(--muted);
    margin-left: 4px;
    font-size: 11px;
  }
  .bottom {
    position: sticky;
    bottom: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    margin-top: 12px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    font-size: 13px;
  }
  .bottom input {
    width: 260px;
    margin-left: 6px;
  }
  .changes {
    margin-top: 12px;
  }
  .muted,
  .hint {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
  }
  .secondary {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 6px 12px;
    font: inherit;
    cursor: pointer;
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 6px;
  }
</style>
