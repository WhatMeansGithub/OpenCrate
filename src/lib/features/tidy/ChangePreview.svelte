<script lang="ts">
  // Proposed changes with a checkbox per field change, plus per-field
  // toggles to include/exclude whole groups (e.g. all Comment changes).
  import { beforeText, type Field } from "$lib/api";
import type { TrackFix } from "$lib/features/tidy/api";

  interface Props {
    fixes: TrackFix[];
    /** Keys of selected changes: `${location}\u0000${field}`. */
    selected: Set<string>;
  }
  let { fixes, selected = $bindable() }: Props = $props();

  const fieldLabel: Record<Field, string> = {
    title: "Title",
    artist: "Artist",
    album: "Album",
    genre: "Genre",
    label: "Label",
    remixer: "Remixer",
    comment: "Comment",
    year: "Year",
  };
  const key = (location: string, field: Field) => `${location}\u0000${field}`;

  const fieldCounts = $derived.by(() => {
    const counts = new Map<Field, number>();
    for (const f of fixes) for (const c of f.changes) counts.set(c.field, (counts.get(c.field) ?? 0) + 1);
    return [...counts.entries()];
  });

  function fieldSelected(field: Field): boolean {
    return fixes.every((f) => f.changes.every((c) => c.field !== field || selected.has(key(f.location, field))));
  }

  function toggleField(field: Field) {
    const on = !fieldSelected(field);
    const next = new Set(selected);
    for (const f of fixes)
      for (const c of f.changes)
        if (c.field === field) {
          if (on) next.add(key(f.location, field));
          else next.delete(key(f.location, field));
        }
    selected = next;
  }

  function toggle(location: string, field: Field) {
    const next = new Set(selected);
    const k = key(location, field);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    selected = next;
  }

  // Only the changes shown here; selections hidden by a filter are kept.
  function setAll(on: boolean) {
    const next = new Set(selected);
    for (const f of fixes)
      for (const c of f.changes) {
        if (on) next.add(key(f.location, c.field));
        else next.delete(key(f.location, c.field));
      }
    selected = next;
  }

  // Rendering thousands of rows at once is slow; show in pages.
  let shown = $state(300);
  $effect(() => {
    void fixes;
    shown = 300;
  });
</script>

<div class="preview">
  <div class="toolbar">
    <span class="muted">Fields:</span>
    {#each fieldCounts as [field, n] (field)}
      <button class="chip" class:on={fieldSelected(field)} onclick={() => toggleField(field)}>
        {fieldLabel[field]} <span class="n">{n}</span>
      </button>
    {/each}
    <span class="spacer"></span>
    <button class="link" onclick={() => setAll(true)}>Select all</button>
    <button class="link" onclick={() => setAll(false)}>Select none</button>
  </div>

  <ul class="rows">
    {#each fixes.slice(0, shown) as f (f.location)}
      <li>
        <div class="track" title={f.location}>{f.display}</div>
        {#each f.changes as c (c.field)}
          <label class="change">
            <input type="checkbox" checked={selected.has(key(f.location, c.field))} onchange={() => toggle(f.location, c.field)} />
            <span class="field">{fieldLabel[c.field]}</span>
            <span class="before">{beforeText(c)}</span>
            <span class="arrow">→</span>
            <span class="after">{c.after || "(empty)"}</span>
          </label>
        {/each}
      </li>
    {/each}
  </ul>
  {#if fixes.length > shown}
    <button class="more" onclick={() => (shown += 300)}>Show more ({fixes.length - shown} remaining)</button>
  {/if}
</div>

<style>
  .preview {
    font-size: 13px;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: 10px;
  }
  .spacer {
    flex: 1;
  }
  .muted {
    color: var(--muted);
  }
  .chip {
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--muted);
    border-radius: 12px;
    padding: 2px 10px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .chip.on {
    background: var(--accent-bg);
    color: var(--text);
    border-color: var(--accent);
  }
  .n {
    opacity: 0.7;
    margin-left: 3px;
  }
  .link {
    background: none;
    border: none;
    color: var(--accent);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .rows {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .rows li {
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
  }
  .track {
    font-weight: 600;
    margin-bottom: 2px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .change {
    display: grid;
    grid-template-columns: 18px 70px minmax(0, 1fr) 16px minmax(0, 1fr);
    gap: 6px;
    align-items: baseline;
    padding: 1px 0;
    cursor: pointer;
  }
  .field {
    color: var(--muted);
    font-size: 12px;
  }
  .before {
    color: var(--before);
    text-decoration: line-through;
    text-decoration-color: var(--before-line);
    word-break: break-word;
  }
  .after {
    color: var(--ok);
    word-break: break-word;
  }
  .arrow {
    color: var(--muted);
  }
  .more {
    margin-top: 8px;
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 4px 10px;
    font: inherit;
    cursor: pointer;
  }
</style>
