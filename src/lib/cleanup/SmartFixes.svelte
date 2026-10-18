<script lang="ts">
  // Smart Fixes: pick a fix, see exactly what it would change, choose which
  // changes to keep.
  import { cleanupScan, type Fix, type SourceSpec, type TrackFix } from "$lib/api";
  import ChangePreview from "./ChangePreview.svelte";

  interface Props {
    source: SourceSpec;
    /** Apply the selected changes; resolves when done. */
    onapply: (fixes: TrackFix[], selected: Set<string>) => Promise<void>;
    applyLabel: string;
    applyDisabled: string | null;
  }
  let { source, onapply, applyLabel, applyDisabled }: Props = $props();

  interface FixInfo {
    id: Fix["kind"];
    title: string;
    description: string;
    fix: () => Fix;
  }
  let spaceChars = $state("_");

  const fixList: FixInfo[] = [
    { id: "fix_casing", title: "Fix casing", description: "Titles, artists and albums that are ALL CAPS or all lowercase become Title Case. Untick stylised names you want to keep.", fix: () => ({ kind: "fix_casing" }) },
    { id: "replace_with_space", title: "Replace with space", description: "Replace characters like _ with spaces.", fix: () => ({ kind: "replace_with_space", chars: [...spaceChars].filter((c) => c.trim()) }) },
    { id: "fix_encoded", title: "Fix encoded characters", description: "Turn web encodings like &amp; or &#39; back into & and '.", fix: () => ({ kind: "fix_encoded" }) },
    { id: "extract_artist", title: "Extract artist from title", description: "For tracks without an artist: split 'Artist - Title' into artist and title.", fix: () => ({ kind: "extract_artist" }) },
    { id: "extract_remixer", title: "Extract remixer", description: "Fill the Remixer field from titles like 'Track (Someone Remix)'. The title stays as it is.", fix: () => ({ kind: "extract_remixer" }) },
    { id: "remove_garbage", title: "Remove garbage", description: "Repair broken characters like 'CafÃ©' → 'Café' and remove invisible characters (e.g. hidden direction marks).", fix: () => ({ kind: "remove_garbage" }) },
    { id: "remove_promo", title: "Remove promotional text", description: "Remove 'Free Download', 'OUT NOW', 'Buy Now', '[Promo]' and similar from any field.", fix: () => ({ kind: "remove_promo" }) },
    { id: "remove_number_prefix", title: "Remove number prefix", description: "Remove track numbers like '01 - ' or '1-03 ' from the start of titles. Titles that really start with a number (e.g. '5 Minutes Late') are left alone.", fix: () => ({ kind: "remove_number_prefix" }) },
    { id: "remove_urls", title: "Remove URLs", description: "Remove web addresses, domains and e-mail addresses (and leftover 'Visit …' text).", fix: () => ({ kind: "remove_urls" }) },
    { id: "add_mix_parentheses", title: "Add mix parentheses", description: "'Track - Original Mix' → 'Track (Original Mix)'.", fix: () => ({ kind: "add_mix_parentheses" }) },
    { id: "tidy_spacing", title: "Tidy spacing", description: "Remove double spaces, spaces at the start or end, and stray separators.", fix: () => ({ kind: "tidy_spacing" }) },
  ];

  let active: FixInfo | null = $state(null);
  let fixes: TrackFix[] = $state([]);
  let selected: Set<string> = $state(new Set());
  let loading = $state(false);
  let error = $state("");
  let applying = $state(false);

  // A different library invalidates the current scan.
  $effect(() => {
    void source;
    active = null;
    fixes = [];
  });

  async function run(info: FixInfo) {
    active = info;
    loading = true;
    error = "";
    fixes = [];
    try {
      fixes = await cleanupScan(source, info.fix());
      selected = new Set(fixes.flatMap((f) => f.changes.map((c) => `${f.location}\u0000${c.field}`)));
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  async function apply() {
    applying = true;
    try {
      await onapply(fixes, selected);
      if (active) await run(active);
    } finally {
      applying = false;
    }
  }
</script>

{#if !active}
  <ul class="cards">
    {#each fixList as info (info.id)}
      <li>
        <button class="card" onclick={() => run(info)}>
          <span class="title">{info.title}</span>
          <span class="desc">{info.description}</span>
        </button>
        {#if info.id === "replace_with_space"}
          <label class="chars">Characters: <input bind:value={spaceChars} maxlength="10" /></label>
        {/if}
      </li>
    {/each}
  </ul>
{:else}
  <div class="head">
    <button class="back" onclick={() => (active = null)}>← All fixes</button>
    <div>
      <h3>{active.title}</h3>
      <p class="desc">{active.description}</p>
    </div>
  </div>
  {#if loading}
    <p class="muted">Scanning…</p>
  {:else if error}
    <p class="banner error">{error}</p>
  {:else if fixes.length === 0}
    <p class="banner ok">Nothing to fix: no tracks need this.</p>
  {:else}
    <div class="applybar">
      <span>{fixes.length} tracks · {selected.size} changes selected</span>
      <button class="primary" disabled={selected.size === 0 || applying || applyDisabled !== null} title={applyDisabled ?? ""} onclick={apply}>
        {applying ? "Applying…" : applyLabel}
      </button>
    </div>
    {#if applyDisabled}<p class="hint">{applyDisabled}</p>{/if}
    <ChangePreview {fixes} bind:selected />
  {/if}
{/if}

<style>
  .cards {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: 10px;
  }
  .card {
    display: block;
    width: 100%;
    text-align: left;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 12px 14px;
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }
  .card:hover {
    border-color: var(--accent);
  }
  .title {
    display: block;
    font-weight: 600;
    margin-bottom: 4px;
  }
  .desc {
    color: var(--muted);
    font-size: 12px;
    margin: 0;
  }
  .chars {
    display: block;
    font-size: 12px;
    color: var(--muted);
    margin: 4px 0 0 4px;
  }
  .chars input {
    width: 70px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 4px;
    padding: 2px 6px;
  }
  .head {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    margin-bottom: 12px;
  }
  .head h3 {
    margin: 0 0 2px;
    font-size: 15px;
  }
  .back {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 4px 10px;
    font: inherit;
    cursor: pointer;
    flex: none;
  }
  .applybar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 8px 12px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    margin-bottom: 8px;
    position: sticky;
    top: 0;
    z-index: 1;
  }
  .primary {
    background: var(--accent);
    color: white;
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .muted,
  .hint {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
  }
  .error {
    background: #3a1d1d;
    color: var(--danger);
  }
  .ok {
    background: #173a26;
    border: 1px solid #2f7a4d;
  }
</style>
