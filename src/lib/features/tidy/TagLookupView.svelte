<script lang="ts">
  // Tidy → Tag lookup: fill in album, year, label and genre from online
  // services. Find tracks → look up → tick → apply (through Tidy's own apply,
  // so it is backed up and can be undone from Backups).
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getSettings, type ChangeSet, type Field, type SourceSpec } from "$lib/api";
  import { isCancelled, progressOf, setActivityText, track, trackRead } from "$lib/status.svelte";
  import {
    tagsFind,
    tagsFindStop,
    tagsScan,
    type TagGap,
    type TagMatch,
    type TagMode,
    type TrackFix,
  } from "./api";

  interface Props {
    /** null = OpenCrate's own library (every song once). */
    source: SourceSpec | null;
    /** Called after files/Engine changed, so imported libraries refresh. */
    onchanged: () => void;
    /** Tidy's apply: asks first, writes, shows progress and the result. Resolves to the result, or null if cancelled/failed. */
    onapply: (fixes: TrackFix[], selected: Set<string>, label: string) => Promise<ChangeSet | null>;
  }
  // `onchanged` is part of the shared tab props; onapply already calls it after writing.
  let { source, onapply }: Props = $props();

  const ROW_H = 88;
  const BUFFER = 6;
  const FIELD_LABELS: { field: Field; label: string }[] = [
    { field: "album", label: "Album" },
    { field: "year", label: "Year" },
    { field: "label", label: "Label" },
    { field: "genre", label: "Genre" },
  ];
  const labelOf = (f: Field) => FIELD_LABELS.find((x) => x.field === f)?.label ?? f;
  const SOURCE_NAMES: Record<string, string> = { itunes: "iTunes", discogs: "Discogs", musicbrainz: "MusicBrainz" };
  const sourceName = (s: string) =>
    s
      .split(",")
      .map((x) => SOURCE_NAMES[x.trim()] ?? x.trim())
      .join(", ");
  const key = (loc: string, f: Field) => `${loc}\u0000${f}`;
  const plural = (n: number, one: string, many: string) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
  const name = (loc: string) => loc.split(/[\\/]/).pop() ?? loc;

  // ---- Options ----
  let fieldOn: Record<string, boolean> = $state({ album: true, year: true, label: true, genre: true });
  let mode: TagMode = $state("fill_empty");
  let onlyMissing = $state(true);
  const fields = $derived(FIELD_LABELS.filter((f) => fieldOn[f.field]).map((f) => f.field));

  let lookingIn = $state("");
  interface SourceStat { source: string; asked: number; exact: number; maybe: number; none: number; failed: number; total_ms: number }
  let lookupStats = $state<SourceStat[]>([]);

  let error = $state("");
  let busy = $state<"" | "scan" | "find">("");
  let progress = $state<{ done: number; total: number } | null>(null);
  let gaps: TagGap[] | null = $state(null);
  let matches: Record<string, TagMatch> = $state({});
  let ticked: Record<string, boolean> = $state({});
  let looked = $state(false);
  let applying = $state(false);
  let appliedNote = $state("");

  let sortKey = $state<"review" | "alpha">("review");
  let sortDesc = $state(false);
  let scrollTop = $state(0);
  let viewH = $state(400);

  // "Also tick uncertain matches": remembered; `autoTicked` marks the rows
  // this box ticked, so switching it off only un-ticks those.
  const TICK_KEY = "opencrate.tags.tickMaybe";
  let tickMaybe = $state(false);
  try {
    tickMaybe = localStorage.getItem(TICK_KEY) === "1";
  } catch {
    /* storage unavailable: default off */
  }
  let autoTicked: Record<string, boolean> = $state({});

  function setTickMaybe(on: boolean) {
    tickMaybe = on;
    try {
      localStorage.setItem(TICK_KEY, on ? "1" : "0");
    } catch {
      /* ignore */
    }
    for (const m of Object.values(matches)) {
      if (!m.needs_review) continue;
      if (on) {
        if (!m.changes.some((c) => ticked[key(m.location, c.field)])) {
          for (const c of m.changes) ticked[key(m.location, c.field)] = true;
          autoTicked[m.location] = true;
        }
      } else if (autoTicked[m.location]) {
        for (const c of m.changes) ticked[key(m.location, c.field)] = false;
      }
    }
    if (!on) autoTicked = {};
  }

  function refreshSettings() {
    getSettings()
      .then((s) => {
        const off = s.art_sources_off ?? [];
        const on = (k: string) => !off.includes(k);
        const names = [
          on("itunes") && "iTunes",
          on("discogs") && s.discogs_token.trim() !== "" && "Discogs",
          on("musicbrainz") && "MusicBrainz",
        ].filter(Boolean);
        lookingIn = names.length ? `Looking in: ${names.join(", ")}` : "No sources switched on (Settings → Tidy & backups)";
      })
      .catch(() => {});
  }

  const unlisteners: UnlistenFn[] = [];
  onMount(() => {
    refreshSettings();
    listen<{ done: number; total: number }>("tags-find-progress", (e) => {
      if (busy !== "find") return;
      progress = e.payload;
      setActivityText(`Looking up tags… ${e.payload.done} of ${e.payload.total}`, progressOf(e.payload.done, e.payload.total));
    }).then((u) => unlisteners.push(u));
    listen<SourceStat[]>("tags-find-stats", (e) => {
      lookupStats = e.payload;
    }).then((u) => unlisteners.push(u));
    listen<TagMatch>("tags-find-result", (e) => {
      if (busy === "find") storeMatch(e.payload);
    }).then((u) => unlisteners.push(u));
  });
  onDestroy(() => unlisteners.forEach((u) => u()));

  function storeMatch(m: TagMatch) {
    matches[m.location] = m;
    const auto = m.needs_review && tickMaybe && m.changes.length > 0;
    for (const c of m.changes) ticked[key(m.location, c.field)] = !m.needs_review || auto;
    if (auto) autoTicked[m.location] = true;
    else delete autoTicked[m.location];
  }

  function resetResults() {
    matches = {};
    ticked = {};
    autoTicked = {};
    looked = false;
    appliedNote = "";
    scrollTop = 0;
  }
  /** Fields, mode or "only missing" changed: earlier results no longer fit. */
  function optionsChanged() {
    resetResults();
    gaps = null;
  }

  // A different library: start over.
  $effect(() => {
    void source;
    resetResults();
    gaps = null;
    error = "";
  });

  async function scan() {
    error = "";
    resetResults();
    busy = "scan";
    progress = null;
    try {
      gaps = await trackRead("Finding tracks…", tagsScan(source, fields, onlyMissing));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      busy = "";
    }
  }

  async function findAll() {
    if (!gaps) return;
    error = "";
    appliedNote = "";
    refreshSettings();
    busy = "find";
    const todo = gaps.filter((g) => !matches[g.location]);
    progress = { done: 0, total: todo.length };
    try {
      const found = await track(`Looking up tags… 0 of ${todo.length}`, tagsFind(todo, fields, mode), stopFind);
      for (const m of found) if (!matches[m.location]) storeMatch(m);
      looked = true;
    } catch (e) {
      error = String(e);
    } finally {
      busy = "";
      progress = null;
    }
  }

  const stopFind = () => tagsFindStop().catch(() => {});

  // ---- List ----
  const label = (g: TagGap) => (g.display || name(g.location)).toLowerCase();
  const hasChanges = (loc: string) => (matches[loc]?.changes.length ?? 0) > 0;
  const rank = (loc: string) => {
    const m = matches[loc];
    if (!m || !m.changes.length) return 2;
    return m.needs_review ? 0 : 1;
  };
  // Only tracks that were looked up are listed (the rest wait for "Look up").
  const rows: TagGap[] = $derived(((gaps as TagGap[] | null) ?? []).filter((g) => matches[g.location] !== undefined));
  const sorted = $derived.by(() => {
    const list = [...rows];
    const alpha = (a: TagGap, b: TagGap) => label(a).localeCompare(label(b));
    if (sortKey === "alpha") list.sort(alpha);
    else list.sort((a, b) => rank(a.location) - rank(b.location) || alpha(a, b));
    if (sortDesc) list.reverse();
    return list;
  });
  const counts = $derived.by(() => {
    let maybe = 0,
      exact = 0,
      none = 0;
    for (const g of rows) {
      const r = rank(g.location);
      if (r === 0) maybe++;
      else if (r === 1) exact++;
      else none++;
    }
    return { maybe, exact, none, pending: (gaps?.length ?? 0) - rows.length };
  });
  const win = $derived.by(() => {
    const first = Math.max(0, Math.floor(scrollTop / ROW_H) - BUFFER);
    const last = Math.min(sorted.length, Math.ceil((scrollTop + viewH) / ROW_H) + BUFFER);
    return { first, last };
  });

  const tickedChanges = $derived(
    rows.reduce((n, g) => n + (matches[g.location]?.changes.filter((c) => ticked[key(g.location, c.field)]).length ?? 0), 0),
  );
  const tickedTracks = $derived(
    rows.filter((g) => matches[g.location]?.changes.some((c) => ticked[key(g.location, c.field)])).length,
  );

  function trackState(loc: string): "all" | "some" | "none" {
    const cs = matches[loc]?.changes ?? [];
    const n = cs.filter((c) => ticked[key(loc, c.field)]).length;
    return n === 0 ? "none" : n === cs.length ? "all" : "some";
  }
  function toggleTrack(loc: string, on: boolean) {
    for (const c of matches[loc]?.changes ?? []) ticked[key(loc, c.field)] = on;
    delete autoTicked[loc];
  }
  function toggleField(loc: string, f: Field, on: boolean) {
    ticked[key(loc, f)] = on;
    delete autoTicked[loc];
  }

  async function apply() {
    if (!gaps || busy !== "" || applying) return;
    const fixes: TrackFix[] = [];
    const selected = new Set<string>();
    for (const g of rows) {
      const m = matches[g.location];
      if (!m) continue;
      const cs = m.changes.filter((c) => ticked[key(g.location, c.field)]);
      if (!cs.length) continue;
      fixes.push({ location: g.location, display: m.display || g.display, changes: cs });
      for (const c of cs) selected.add(key(g.location, c.field));
    }
    if (!fixes.length) return;
    applying = true;
    error = "";
    try {
      const r = await onapply(fixes, selected, "Tag lookup");
      if (r) {
        const done = new Set(r.entries.filter((e) => !e.error).map((e) => e.location));
        gaps = gaps.filter((g) => !done.has(g.location));
        for (const loc of done) {
          delete matches[loc];
          delete autoTicked[loc];
        }
        appliedNote = `Filled in tags for ${plural(done.size, "track", "tracks")}. You can undo this from the Backups tab.`;
      }
    } finally {
      applying = false;
    }
  }
</script>

<div class="tags">
  {#if error}
    <div class="error">
      <span>{error}</span>
      <button class="x" onclick={() => (error = "")} aria-label="Dismiss">×</button>
    </div>
  {/if}

  <div class="run-slot">
  {#if busy === "find" && progress}
    <div class="run">
      <span>Looking up tags… {progress.done} of {progress.total}</span>
      <div class="bar"><div style="width: {progress.total ? (100 * progress.done) / progress.total : 0}%"></div></div>
    </div>
  {/if}
  </div>

  <section>
    <h3>Tag lookup</h3>
    <p class="muted intro">
      Fills in the album, year, label and genre of tracks from online services. Nothing is changed until you apply.
    </p>
    <div class="row">
      <span class="muted">Fill in:</span>
      {#each FIELD_LABELS as f (f.field)}
        <label class="chk"><input type="checkbox" bind:checked={fieldOn[f.field]} onchange={optionsChanged} disabled={busy !== ""} /> {f.label}</label>
      {/each}
    </div>
    <div class="row">
      <label>Mode
        <select bind:value={mode} onchange={optionsChanged} disabled={busy !== ""}>
          <option value="fill_empty">Fill empty fields only</option>
          <option value="overwrite">Replace differing values too</option>
        </select>
      </label>
      <label class="chk"><input type="checkbox" bind:checked={onlyMissing} onchange={optionsChanged} disabled={busy !== ""} /> Only tracks missing something</label>
    </div>
    <p class="note muted">Only these fields are changed. Titles and artists are never touched and nothing is ever cleared.</p>
    <div class="row">
      <button class="primary" onclick={scan} disabled={busy !== "" || applying || fields.length === 0}>{gaps ? "Find tracks again" : "Find tracks"}</button>
      {#if gaps && gaps.length > 0}
        {#if busy === "find"}
          <button onclick={stopFind}>Stop</button>
        {:else}
          <button onclick={findAll} disabled={busy !== "" || applying || counts.pending === 0}>{looked ? "Look up the rest" : "Look up online"}</button>
        {/if}
        <label class="chk"><input type="checkbox" checked={tickMaybe} onchange={(e) => setTickMaybe(e.currentTarget.checked)} /> Also tick uncertain (Maybe) matches</label>
      {/if}
      {#if gaps}<span class="muted">{plural(gaps.length, "track", "tracks")} to look up.</span>{/if}
    </div>
    {#if lookingIn}<div class="muted small">{lookingIn}</div>{/if}
    {#if lookupStats.length && looked}
      <div class="muted small" title="Each source is only asked about tracks the ones before it didn't match exactly.">
        Last lookup:
        {#each lookupStats as st, i}{i ? " · " : " "}{sourceName(st.source)} matched {st.exact}{st.maybe ? ` (+${st.maybe} maybe)` : ""} of {st.asked} asked{st.failed ? `, ${st.failed} failed` : ""}{/each}
      </div>
    {/if}
    {#if gaps && gaps.length === 0}
      <p class="muted">No tracks to look up{onlyMissing ? ": none is missing the chosen fields" : ""}.</p>
    {/if}
    {#if appliedNote}<div class="result">{appliedNote}</div>{/if}

    {#if rows.length > 0}
      <div class="row sortbar">
        <label>Sort by
          <select bind:value={sortKey} onchange={() => (scrollTop = 0)}>
            <option value="review">Review order</option>
            <option value="alpha">Alphabetical</option>
          </select>
        </label>
        <button onclick={() => (sortDesc = !sortDesc)} aria-label="Reverse the order" title="Reverse the order">{sortDesc ? "↓ Descending" : "↑ Ascending"}</button>
        <span class="muted">{counts.maybe.toLocaleString()} maybe · {counts.exact.toLocaleString()} exact · {counts.none.toLocaleString()} no match{counts.pending > 0 ? ` · ${counts.pending.toLocaleString()} not yet looked up` : ""}</span>
      </div>
      <div class="scroller" role="list" aria-label="Tag suggestions" bind:clientHeight={viewH} onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
        <div class="spacer" style:height="{sorted.length * ROW_H}px">
          {#each sorted.slice(win.first, win.last) as g, i (g.location)}
            {@const m = matches[g.location]}
            {@const st = trackState(g.location)}
            <div class="item" class:dim={!hasChanges(g.location)} role="listitem" style:top="{(win.first + i) * ROW_H}px" style:height="{ROW_H}px">
              <input
                type="checkbox"
                checked={st === "all"}
                indeterminate={st === "some"}
                disabled={!hasChanges(g.location)}
                onchange={(e) => toggleTrack(g.location, e.currentTarget.checked)}
                aria-label="Apply this track's changes"
              />
              <div class="info">
                <div class="head">
                  <span class="t" title={g.location}>{g.display || name(g.location)}</span>
                  {#if hasChanges(g.location)}
                    <span class="badge {m.needs_review ? 'maybe' : 'exact'}">{m.needs_review ? "Maybe" : "Exact"}</span>
                    {#if m.suggestion}<span class="muted small">{sourceName(m.suggestion.source)}</span>{/if}
                  {/if}
                </div>
                {#if hasChanges(g.location)}
                  <div class="changes">
                    {#each m.changes as c (c.field)}
                      <label class="change" title="{labelOf(c.field)}: {c.before || '—'} → {c.after}">
                        <input type="checkbox" checked={ticked[key(g.location, c.field)] ?? false} onchange={(e) => toggleField(g.location, c.field, e.currentTarget.checked)} />
                        <span class="t">{labelOf(c.field)}: <span class="muted">{c.before || "—"}</span> → <b>{c.after}</b></span>
                      </label>
                    {/each}
                  </div>
                {:else}
                  <div class="muted small">{m.error ? `Lookup failed: ${m.error}` : m.suggestion ? "Nothing to change" : "No match"}</div>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      </div>
      <div class="row">
        <button class="action-btn" onclick={apply} disabled={busy !== "" || applying || tickedChanges === 0}>Apply {tickedChanges.toLocaleString()} {tickedChanges === 1 ? "change" : "changes"} to {tickedTracks.toLocaleString()} {tickedTracks === 1 ? "track" : "tracks"}</button>
        <span class="muted">Exact matches are ticked; check "Maybe" ones before applying them.</span>
      </div>
    {/if}
  </section>
</div>

<style>
  .tags {
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 1100px;
    font-size: 13px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  p {
    margin: 0;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
  }
  .chk {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
  }
  .sortbar select,
  .sortbar button,
  .row select {
    font: inherit;
  }
  .error {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 12px;
    border-radius: 6px;
    background: var(--danger-bg);
    color: var(--danger);
  }
  .x {
    background: none;
    border: none;
    color: inherit;
    font-size: 16px;
    cursor: pointer;
    align-self: flex-start;
  }
  .run-slot {
    min-height: 40px;
  }
  .run {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .bar {
    height: 4px;
    background: var(--border);
    border-radius: 2px;
    overflow: hidden;
    max-width: 420px;
  }
  .bar > div {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s;
  }
  .result {
    padding: 8px 12px;
    border-radius: 6px;
    background: var(--ok-bg);
    line-height: 1.5;
  }
  .action-btn {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 4px;
    padding: 11px 22px;
    font: inherit;
    font-size: 15px;
    font-weight: 600;
    cursor: pointer;
  }
  .action-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .scroller {
    height: max(320px, calc(100vh - 460px));
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .spacer {
    position: relative;
  }
  .item {
    position: absolute;
    left: 0;
    right: 0;
    box-sizing: border-box;
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 10px;
    overflow: hidden;
  }
  .item.dim {
    opacity: 0.55;
  }
  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .head .t {
    font-weight: 600;
  }
  .t {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .changes {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 2px 16px;
  }
  .change {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    cursor: pointer;
  }
  .badge {
    flex: none;
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 10px;
    background: var(--border);
  }
  .badge.exact {
    background: var(--ok-bg);
    color: var(--ok);
  }
  .badge.maybe {
    background: var(--warn-bg);
    color: var(--warn-text);
  }
</style>
