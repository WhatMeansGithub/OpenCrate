<script lang="ts">
  // Smart fixes: tick the fixes you want, scan once, review the combined result,
  // choose which changes to keep. After a scan, click a fix to show only
  // its changes. Both columns scroll independently.
  import { isCancelled, trackRead } from "$lib/status.svelte";
  import { untrack } from "svelte";
  import { type SourceSpec } from "$lib/api";
import { cleanupScan, type Fix, type TrackFix } from "$lib/features/tidy/api";
  import ChangePreview from "./ChangePreview.svelte";

  interface Props {
    /** null = OpenCrate's own library; these views only show once a library is chosen. */
    source: SourceSpec | null;
    /** Apply the selected changes; resolves when done. */
    onapply: (fixes: TrackFix[], selected: Set<string>, label: string) => Promise<void>;
    applyLabel: string;
    applyDisabled: string | null;
  }
  let { source, onapply, applyLabel, applyDisabled }: Props = $props();

  interface FixInfo {
    id: Fix["kind"];
    title: string;
    description: string;
  }
  const fixList: FixInfo[] = [
    { id: "remove_garbage", title: "Repair broken characters", description: "'CafÃ©' → 'Café', and remove invisible characters such as hidden direction marks." },
    { id: "fix_encoded", title: "Decode web characters", description: "&amp; → & and &#39; → an apostrophe, and similar web encodings." },
    { id: "remove_promo", title: "Remove promotional text", description: "'Free Download', 'OUT NOW', 'Buy Now', '[Promo]' and similar, in any field." },
    { id: "remove_urls", title: "Remove web addresses", description: "URLs, domains and e-mail addresses, including leftover 'Visit …' text and empty brackets." },
    { id: "replace_with_space", title: "Replace characters with spaces", description: "Turn the characters you pick below into spaces, e.g. 'Ket_Robinson_Body_Spell' → 'Ket Robinson Body Spell'." },
    { id: "remove_number_prefix", title: "Remove track numbers from titles", description: "'01 - Title' or '1-03 Title' → 'Title'. Titles that really start with a number (e.g. '5 Minutes Late') are left alone." },
    { id: "extract_artist", title: "Split artist out of the title", description: "For tracks without an artist: 'Artist - Title' becomes artist + title. For tracks with one, a title starting with that same artist loses it: 'Cristina Lazic - Jumpin'' → 'Jumpin''." },
    { id: "remove_label_suffix", title: "Remove the label from titles", description: "'Jumpin' (Original Mix) - Bamboleo' → 'Jumpin' (Original Mix)', when the end matches the track's label (or the label in an album like 'Cabeza EP - Bamboleo Records')." },
    { id: "add_mix_parentheses", title: "Put mix names in parentheses", description: "'Track - Original Mix' → 'Track (Original Mix)'." },
    { id: "extract_remixer", title: "Fill in the remixer", description: "From titles like 'Track (Someone Remix)'. The title itself stays the same." },
    { id: "fix_casing", title: "Fix ALL CAPS / all lowercase", description: "Title Case for titles, artists and albums written entirely in capitals or lowercase. Untick stylised names you want to keep." },
    { id: "tidy_spacing", title: "Tidy spacing", description: "Double spaces, spaces at the start or end, and stray separators." },
    { id: "repair_dates", title: "Repair broken dates", description: "Dates in the file's tags that apps can't read, such as a year written '25-08-2017': Rekordbox shows 25, and the file's artwork and tags can't be read. The file and the library get the year (2017)." },
  ];

  // Common characters to turn into spaces, plus any others the user types.
  const commonChars: [string, string][] = [
    ["_", "underscore"],
    ["+", "plus"],
    ["~", "tilde"],
    [".", "dot"],
    ["|", "bar"],
  ];
  let spaceChars = $state(new Set(["_"]));
  let extraChars = $state("");
  const allSpaceChars = $derived([...new Set([...spaceChars, ...[...extraChars].filter((c) => c.trim())])]);

  // Comments with a web address are nearly always ads for a site, a
  // converter or a shop, so by default the whole comment goes.
  let wholeComment = $state(true);

  let enabled = $state(new Set<Fix["kind"]>(fixList.map((f) => f.id)));
  let fixes: TrackFix[] | null = $state(null);
  let selected: Set<string> = $state(new Set());
  let loading = $state(false);
  /** Re-scanning after a fix was toggled; the old results stay visible. */
  let updating = $state(false);
  let error = $state("");
  let applying = $state(false);
  /** Show only changes made by this fix (after a scan). */
  let filterFix: Fix["kind"] | null = $state(null);
  let search = $state("");

  // A different library invalidates the scan.
  $effect(() => {
    void source;
    fixes = null;
    filterFix = null;
  });

  // Toggling fixes after a scan re-scans in the background (fixes combine,
  // so results can't simply be hidden), keeping what the user unticked.
  let rescanTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void [enabled, allSpaceChars, wholeComment];
    untrack(() => {
      if (fixes === null) return;
      if (filterFix && !enabled.has(filterFix)) filterFix = null;
      clearTimeout(rescanTimer);
      rescanTimer = setTimeout(() => {
        if (enabled.size === 0) fixes = null;
        else scan(true);
      }, 250);
    });
  });

  // How many changes each fix contributed to.
  const perFix = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const f of fixes ?? []) for (const c of f.changes) for (const k of c.by) counts.set(k, (counts.get(k) ?? 0) + 1);
    return counts;
  });

  // The fix list filtered by the chosen fix and the search text.
  const shown = $derived.by(() => {
    if (!fixes) return [];
    const q = search.trim().toLowerCase();
    const out: TrackFix[] = [];
    for (const f of fixes) {
      const changes = f.changes.filter(
        (c) =>
          (!filterFix || c.by.includes(filterFix)) &&
          (!q || f.display.toLowerCase().includes(q) || c.before.toLowerCase().includes(q) || c.after.toLowerCase().includes(q)),
      );
      if (changes.length) out.push({ ...f, changes });
    }
    return out;
  });
  const shownChanges = $derived(shown.reduce((n, f) => n + f.changes.length, 0));

  function toggleFix(id: Fix["kind"]) {
    const next = new Set(enabled);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    enabled = next;
  }

  /** Clicking a fix's name: filter the results to it after a scan,
   *  otherwise just toggle it. */
  function clickFix(id: Fix["kind"]) {
    if (fixes && enabled.has(id)) filterFix = filterFix === id ? null : id;
    else toggleFix(id);
  }

  function toggleChar(c: string) {
    const next = new Set(spaceChars);
    if (next.has(c)) next.delete(c);
    else next.add(c);
    spaceChars = next;
  }

  function chosenFixes(): Fix[] {
    return fixList
      .filter((f) => enabled.has(f.id))
      .map((f) =>
        f.id === "replace_with_space"
          ? { kind: f.id, chars: allSpaceChars }
          : f.id === "remove_urls"
            ? { kind: f.id, whole_comment: wholeComment }
            : { kind: f.id },
      ) as Fix[];
  }

  const keysOf = (list: TrackFix[]) => list.flatMap((f) => f.changes.map((c) => `${f.location}\u0000${c.field}`));

  let scanId = 0;
  /** Scan with the ticked fixes. `keepChoices`: changes the user unticked
   * stay unticked (else everything starts selected). */
  async function scan(keepChoices = false) {
    const id = ++scanId;
    const unticked = keepChoices && fixes ? keysOf(fixes).filter((k) => !selected.has(k)) : [];
    if (keepChoices) updating = true;
    else {
      loading = true;
      filterFix = null;
    }
    error = "";
    try {
      const result = await trackRead("Scanning library…", cleanupScan(source, chosenFixes()));
      if (id !== scanId) return; // a newer scan has started
      const skip = new Set(unticked);
      fixes = result;
      selected = new Set(keysOf(result).filter((k) => !skip.has(k)));
    } catch (e) {
      if (id === scanId && !isCancelled(e)) error = String(e);
    } finally {
      if (id === scanId) {
        loading = false;
        updating = false;
      }
    }
  }

  async function apply() {
    if (!fixes) return;
    applying = true;
    try {
      const names = fixList.filter((f) => enabled.has(f.id)).map((f) => f.title);
      await onapply(fixes, selected, `Smart fixes: ${names.length > 3 ? `${names.length} fixes` : names.join(", ")}`);
      await scan(true);
    } finally {
      applying = false;
    }
  }
</script>

<div class="layout">
  <section class="list">
    <div class="list-head">
      <h3>Fixes</h3>
      <button class="link" onclick={() => (enabled = new Set(fixList.map((f) => f.id)))}>All</button>
      <button class="link" onclick={() => (enabled = new Set())}>None</button>
    </div>
    {#if fixes}
      <p class="hint">Click a fix to show only its changes. Ticking or unticking one updates the results.</p>
    {/if}
    <ul>
      {#each fixList as info (info.id)}
        {@const count = perFix.get(info.id) ?? 0}
        <li class:filtered={filterFix === info.id} class:off={!enabled.has(info.id)}>
          <div class="fix">
            <label class="tick" title="Use this fix">
              <input type="checkbox" checked={enabled.has(info.id)} onchange={() => toggleFix(info.id)} aria-label="Use {info.title}" />
            </label>
            <button class="fix-body" onclick={() => clickFix(info.id)}>
              <span class="title-row">
                <span class="title">{info.title}</span>
                {#if fixes && enabled.has(info.id)}
                  <span class="badge" class:zero={count === 0}>{count}</span>
                {/if}
              </span>
              <span class="desc">{info.description}</span>
            </button>
          </div>
          {#if info.id === "remove_urls" && enabled.has(info.id)}
            <div class="choice">
              <span class="muted">In comments:</span>
              <label><input type="radio" name="url-comment" checked={wholeComment} onchange={() => (wholeComment = true)} /> clear the whole comment</label>
              <label><input type="radio" name="url-comment" checked={!wholeComment} onchange={() => (wholeComment = false)} /> remove only the address</label>
            </div>
          {/if}
          {#if info.id === "replace_with_space" && enabled.has(info.id)}
            <div class="chars">
              {#each commonChars as [c, name] (c)}
                <button class="char" class:on={spaceChars.has(c)} onclick={() => toggleChar(c)} title={name}>{c}</button>
              {/each}
              <input placeholder="others…" bind:value={extraChars} maxlength="12" title="Type any other characters to replace, e.g. #*" />
            </div>
          {/if}
        </li>
      {/each}
    </ul>
    <div class="scan-wrap">
      <button class="primary scan" onclick={() => scan()} disabled={enabled.size === 0 || loading}>
        {loading ? "Scanning…" : `Scan with ${enabled.size} fix${enabled.size === 1 ? "" : "es"}`}
      </button>
    </div>
  </section>

  <section class="results" class:stale={updating}>
    {#if error}
      <p class="banner error">{error}</p>
    {:else if fixes === null}
      <p class="muted">Tick the fixes you want and press “Scan”. You'll see every change before anything is written.</p>
    {:else if fixes.length === 0}
      <p class="banner ok">All good: none of the selected fixes are needed.</p>
    {:else}
      <div class="applybar">
        <div class="filters">
          <input class="search" type="search" placeholder="Search tracks and values…" bind:value={search} />
          {#if filterFix}
            <button class="pill" onclick={() => (filterFix = null)}>
              {fixList.find((f) => f.id === filterFix)?.title} ✕
            </button>
          {/if}
          <span class="muted">
            {#if filterFix || search.trim()}
              showing {shownChanges.toLocaleString()} of
            {/if}
            {fixes.reduce((n, f) => n + f.changes.length, 0).toLocaleString()} changes · {selected.size.toLocaleString()} selected
          </span>
          {#if updating}<span class="muted">Updating…</span>{/if}
        </div>
        <button class="primary" disabled={selected.size === 0 || applying || applyDisabled !== null} title={applyDisabled ?? ""} onclick={apply}>
          {applying ? "Applying…" : applyLabel}
        </button>
      </div>
      {#if applyDisabled}<p class="hint">{applyDisabled}</p>{/if}
      {#if shown.length === 0}
        <p class="muted">No changes match the filter.</p>
      {:else}
        <ChangePreview fixes={shown} bind:selected />
      {/if}
    {/if}
  </section>
</div>

<style>
  /* Two columns that scroll independently and fill the available height. */
  .layout {
    display: grid;
    grid-template-columns: minmax(300px, 380px) 1fr;
    gap: 20px;
    height: 100%;
    min-height: 0;
    font-size: 13px;
  }
  .list,
  .results {
    overflow-y: auto;
    min-height: 0;
    padding-right: 6px;
  }
  .list {
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 10px 10px 0;
  }
  .list-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 0 0 8px;
    flex: 1;
  }
  ul {
    list-style: none;
    padding: 0;
    margin: 0 0 12px;
  }
  li {
    border-bottom: 1px solid var(--border);
    padding: 6px 4px;
    border-radius: 6px;
  }
  li.filtered {
    background: var(--accent-bg);
  }
  li.off .title {
    color: var(--muted);
  }
  .fix {
    display: grid;
    grid-template-columns: 30px 1fr;
    gap: 4px;
    align-items: start;
  }
  /* A generous click area around a larger checkbox. */
  .tick {
    display: flex;
    justify-content: center;
    padding: 2px 0 8px;
    margin: -2px 0 -8px;
    cursor: pointer;
    border-radius: 5px;
  }
  .tick:hover {
    background: var(--hover);
  }
  .tick input {
    width: 18px;
    height: 18px;
    margin: 1px 0 0;
    cursor: pointer;
    accent-color: var(--accent);
  }
  .fix-body {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .title-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .title {
    font-weight: 600;
  }
  .badge {
    margin-left: auto;
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 9px;
    padding: 0 7px;
    font-size: 11px;
    font-weight: 600;
  }
  .badge.zero {
    background: var(--border);
    color: var(--muted);
  }
  .desc {
    display: block;
    color: var(--muted);
    font-size: 12px;
    margin-top: 1px;
  }
  .choice {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 6px 0 0 34px;
    font-size: 12px;
  }
  .choice label {
    cursor: pointer;
  }
  .chars {
    display: flex;
    gap: 4px;
    margin: 6px 0 0 34px;
    align-items: center;
  }
  .char {
    width: 28px;
    height: 26px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--muted);
    border-radius: 5px;
    font: inherit;
    font-family: ui-monospace, monospace;
    cursor: pointer;
  }
  .char.on {
    background: var(--accent-bg);
    border-color: var(--accent);
    color: var(--text);
  }
  .chars input {
    width: 90px;
    height: 24px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 5px;
    padding: 0 6px;
    font-family: ui-monospace, monospace;
  }
  .link {
    background: none;
    border: none;
    color: var(--accent);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  /* Keep the scan button visible at the bottom of the left column. */
  .scan-wrap {
    position: sticky;
    bottom: 0;
    background: var(--panel);
    padding: 8px 0 10px;
    margin-top: auto;
  }
  .scan {
    width: 100%;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 8px 14px;
    font: inherit;
    cursor: pointer;
    flex: none;
  }
  .primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .applybar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    margin-bottom: 8px;
    position: sticky;
    top: 0;
    z-index: 1;
  }
  .filters {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .search {
    width: 240px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 5px 9px;
    font: inherit;
  }
  .pill {
    background: var(--accent-bg);
    border: 1px solid var(--accent);
    color: var(--text);
    border-radius: 12px;
    padding: 2px 10px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .results.stale :global(.preview) {
    opacity: 0.6;
  }
  .muted,
  .hint {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    margin: 0 0 6px;
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
  }
  .error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .ok {
    background: var(--ok-bg);
    border: 1px solid var(--ok-border);
  }
</style>
