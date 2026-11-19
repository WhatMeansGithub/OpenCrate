<script lang="ts">
  // Make or change a smart playlist: a name, "match all / any", and rules.
  // The list of songs is worked out live by the backend; the count here
  // updates while editing, nothing is saved until Save.
  import { onMount, untrack } from "svelte";
  import { listPlaylists, type PlaylistRow } from "$lib/api";
  import { flash } from "$lib/status.svelte";
  import { listTagsForRules, smartCount, smartValues, smartCreate, smartUpdate, type SmartPlaylist, type SmartRule } from "./smartApi";

  interface Props {
    sourceId: number;
    /** The playlist being changed; none = a new one. */
    existing?: SmartPlaylist;
    onclose: () => void;
    onsaved: (p: SmartPlaylist) => void;
  }
  let { sourceId, existing, onclose, onsaved }: Props = $props();

  /** Offer "key is compatible with" (harmonic neighbours). Set to false if the backend lacks it. */
  const KEY_COMPATIBLE = true;

  type Kind = "text" | "tag" | "number" | "rating" | "year" | "key" | "date" | "playlist";
  interface Op {
    id: string;
    label: string;
    /** 0 = no value, 2 = two values (a range). */
    values?: 0 | 1 | 2;
  }
  const TEXT_OPS: Op[] = [
    { id: "contains", label: "contains" },
    { id: "not_contains", label: "doesn't contain" },
    { id: "is", label: "is" },
    { id: "not_is", label: "is not" },
    { id: "starts_with", label: "starts with" },
    { id: "is_empty", label: "is empty", values: 0 },
    { id: "not_empty", label: "is not empty", values: 0 },
  ];
  const FIELDS: { id: string; label: string; kind: Kind; ops: Op[] }[] = [
    ...(["title", "artist", "album", "genre", "label", "comment"] as const).map((id) => ({
      id,
      label: id[0].toUpperCase() + id.slice(1),
      kind: "text" as Kind,
      ops: TEXT_OPS,
    })),
    { id: "tag", label: "Tag", kind: "tag", ops: [{ id: "has", label: "has" }, { id: "not_has", label: "doesn't have" }] },
    {
      id: "bpm",
      label: "BPM",
      kind: "number",
      ops: [{ id: "between", label: "is between", values: 2 }, { id: "gte", label: "is at least" }, { id: "lte", label: "is at most" }, { id: "is", label: "is" }],
    },
    { id: "rating", label: "Rating", kind: "rating", ops: [{ id: "gte", label: "is at least" }, { id: "lte", label: "is at most" }, { id: "is", label: "is" }] },
    { id: "year", label: "Year", kind: "year", ops: [{ id: "is", label: "is" }, { id: "gte", label: "is from" }, { id: "lte", label: "is up to" }] },
    {
      id: "key",
      label: "Key",
      kind: "key",
      ops: [{ id: "is", label: "is" }, ...(KEY_COMPATIBLE ? [{ id: "compatible", label: "is compatible with" }] : [])],
    },
    {
      id: "date_added",
      label: "Date added",
      kind: "date",
      ops: [{ id: "in_last_days", label: "is in the last (days)" }, { id: "before", label: "is before" }, { id: "after", label: "is after" }],
    },
    { id: "in_playlist", label: "Playlist", kind: "playlist", ops: [{ id: "in", label: "is in" }, { id: "not_in", label: "is not in" }] },
  ];
  const field = (id: string) => FIELDS.find((f) => f.id === id) ?? FIELDS[0];
  const opOf = (r: SmartRule) => field(r.field).ops.find((o) => o.id === r.op) ?? field(r.field).ops[0];

  const blank = (): SmartRule => ({ field: "title", op: "contains", value: "", value2: "" });

  // The dialog is opened per playlist, so the starting values are read once.
  const start = untrack(() => existing);
  let name = $state(start?.name ?? "");
  let matchAll = $state(start?.match_all ?? true);
  let rules: SmartRule[] = $state(start?.rules.length ? start.rules.map((r) => ({ ...r })) : [blank()]);
  let tags: { id: number; name: string }[] = $state([]);
  let playlists: { id: number; path: string }[] = $state([]);
  /** Suggestions for text fields, read once per field (genre, artist, album, label). */
  const SUGGESTED = ["genre", "artist", "album", "label"];
  let suggestions: Record<string, string[]> = $state({});
  $effect(() => {
    for (const r of rules) {
      if (SUGGESTED.includes(r.field) && !(r.field in untrack(() => suggestions))) {
        suggestions[r.field] = [];
        smartValues(sourceId, r.field)
          .then((v) => (suggestions[r.field] = v))
          .catch(() => {});
      }
    }
  });
  let busy = $state(false);
  let count: number | null = $state(null);
  let countError = $state("");

  onMount(async () => {
    tags = await listTagsForRules().catch(() => []);
    const rows: PlaylistRow[] = await listPlaylists(sourceId).catch(() => []);
    const byId = new Map(rows.map((r) => [r.id, r]));
    const pathOf = (r: PlaylistRow): string => {
      const parent = r.parent_id !== null ? byId.get(r.parent_id) : undefined;
      return parent ? `${pathOf(parent)} / ${r.name}` : r.name;
    };
    playlists = rows.filter((r) => !r.is_folder).map((r) => ({ id: r.id, path: pathOf(r) }));
  });

  /** Fields changed: pick the first operator that fits and clear the values. */
  function setField(r: SmartRule, id: string) {
    r.field = id;
    r.op = field(id).ops[0].id;
    r.value = field(id).kind === "rating" ? "3" : "";
    r.value2 = "";
  }
  function setOp(r: SmartRule, id: string) {
    r.op = id;
    if (opOf(r).values === 0) r.value = r.value2 = "";
  }

  const complete = (r: SmartRule) => {
    const v = opOf(r).values ?? 1;
    return v === 0 || (r.value.trim() !== "" && (v < 2 || r.value2.trim() !== ""));
  };
  const ready = $derived(name.trim() !== "" && rules.length > 0 && rules.every(complete));

  // Live count, a moment after the last change. Incomplete rules aren't sent.
  $effect(() => {
    const all = matchAll;
    const sent = rules.filter(complete).map((r) => ({ ...r }));
    const ok = rules.length > 0 && sent.length === rules.length;
    let stale = false;
    const timer = setTimeout(async () => {
      if (!ok) {
        count = null;
        countError = "";
        return;
      }
      try {
        const n = await smartCount(sourceId, all, sent);
        if (stale) return;
        count = n;
        countError = "";
      } catch (e) {
        if (stale) return;
        count = null;
        countError = String(e);
      }
    }, 300);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  });

  async function save() {
    if (!ready || busy) return;
    busy = true;
    try {
      const list = rules.map((r) => ({ ...r, value: r.value.trim(), value2: r.value2.trim() }));
      const saved = existing
        ? await smartUpdate(existing.id, name.trim(), matchAll, list)
        : await smartCreate(sourceId, name.trim(), matchAll, list);
      onsaved(saved);
      onclose();
    } catch (e) {
      flash(`Couldn't save the smart playlist: ${e}`, 8000);
    } finally {
      busy = false;
    }
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") onclose();
    else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void save();
  }
</script>

<svelte:window onkeydown={key} />
<div class="backdrop" role="presentation" onclick={onclose}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Smart playlist" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
    <header>
      <h2>{existing ? "Edit smart playlist" : "New smart playlist"}</h2>
      <button class="close" onclick={onclose} aria-label="Close">✕</button>
    </header>

    <label class="name">
      <span>Name</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input type="text" autofocus bind:value={name} />
    </label>

    <p class="match">
      Match
      <select bind:value={matchAll}>
        <option value={true}>all</option>
        <option value={false}>any</option>
      </select>
      of the following:
    </p>

    <div class="rules">
      {#each rules as r, i (i)}
        {@const f = field(r.field)}
        {@const op = opOf(r)}
        <div class="rule">
          <select aria-label="Field" value={r.field} onchange={(e) => setField(r, e.currentTarget.value)}>
            {#each FIELDS as x (x.id)}<option value={x.id}>{x.label}</option>{/each}
          </select>
          <select aria-label="Condition" value={r.op} onchange={(e) => setOp(r, e.currentTarget.value)}>
            {#each f.ops as o (o.id)}<option value={o.id}>{o.label}</option>{/each}
          </select>
          {#if op.values === 0}
            <span class="fill"></span>
          {:else if f.kind === "tag"}
            <select aria-label="Tag" class="fill" bind:value={r.value}>
              <option value="" disabled>Choose a tag…</option>
              {#each tags as t (t.id)}<option value={String(t.id)}>{t.name}</option>{/each}
            </select>
          {:else if f.kind === "rating"}
            <select aria-label="Stars" class="fill" bind:value={r.value}>
              {#each [0, 1, 2, 3, 4, 5] as n (n)}<option value={String(n)}>{n === 0 ? "No stars" : "★".repeat(n) + ` (${n})`}</option>{/each}
            </select>
          {:else if f.kind === "playlist"}
            <select aria-label="Playlist" class="fill" bind:value={r.value}>
              <option value="" disabled>Choose a playlist…</option>
              {#each playlists as p (p.id)}<option value={String(p.id)}>{p.path}</option>{/each}
            </select>
          {:else if f.kind === "date" && op.id !== "in_last_days"}
            <input aria-label="Date" class="fill" type="date" bind:value={r.value} />
          {:else if f.kind === "number" || f.kind === "year" || op.id === "in_last_days"}
            <input
              aria-label="Value"
              class="fill"
              type="text"
              inputmode="decimal"
              placeholder={op.id === "in_last_days" ? "30" : ""}
              bind:value={r.value}
            />
            {#if op.values === 2}
              <span class="and">and</span>
              <input aria-label="Upper value" class="fill" type="text" inputmode="decimal" bind:value={r.value2} />
            {/if}
          {:else}
            <input
              aria-label="Value"
              class="fill"
              type="text"
              autocomplete="off"
              list={SUGGESTED.includes(r.field) ? `smart-values-${r.field}` : undefined}
              placeholder={f.kind === "key" ? "e.g. 8A or Am" : ""}
              bind:value={r.value}
            />
          {/if}
          <button class="close" aria-label="Remove rule" title="Remove rule" disabled={rules.length === 1} onclick={() => (rules = rules.filter((_, j) => j !== i))}>✕</button>
        </div>
      {/each}
    </div>
    {#each SUGGESTED as field (field)}
      <datalist id="smart-values-{field}">
        {#each suggestions[field] ?? [] as v (v)}<option value={v}></option>{/each}
      </datalist>
    {/each}
    <button class="secondary compact add" onclick={() => (rules = [...rules, blank()])}>Add rule</button>

    <p class="count" class:error={countError !== ""}>
      {#if countError}{countError}{:else if count !== null}{count.toLocaleString()} {count === 1 ? "song matches" : "songs match"}{:else}&nbsp;{/if}
    </p>

    <footer>
      <button class="secondary" onclick={onclose}>Cancel</button>
      <button class="primary" onclick={save} disabled={!ready || busy}>{busy ? "Saving…" : "Save"}</button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.5);
  }
  .dialog {
    width: min(720px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    padding: 16px 20px 20px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
    color: var(--text);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 16px;
  }
  p {
    margin: 4px 0;
  }
  .close {
    border: none;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 14px;
  }
  .close:disabled {
    opacity: 0.3;
    cursor: default;
  }
  label.name {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 12px;
    color: var(--muted);
  }
  input,
  select {
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    min-width: 0;
  }
  input:focus,
  select:focus {
    outline: none;
    border-color: var(--accent);
  }
  .match {
    margin: 12px 0 6px;
    color: var(--muted);
    font-size: 13px;
  }
  .rules {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 8px;
  }
  .rule {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .fill {
    flex: 1;
  }
  .and {
    color: var(--muted);
    font-size: 12px;
  }
  .count {
    margin: 12px 0 0;
    color: var(--muted);
    font-size: 13px;
  }
  .count.error {
    color: var(--warn);
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
</style>
