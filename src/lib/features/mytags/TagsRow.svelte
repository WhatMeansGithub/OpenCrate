<script lang="ts">
  // Tags row of the Edit info dialog. Tags live only in OpenCrate's database,
  // so changes are saved at once (not with the dialog's Save button).
  import { onMount } from "svelte";
  import { flash } from "$lib/status.svelte";
  import { mytagsCreate, mytagsForTracks, mytagsList, mytagsSet, type TagInfo } from "./api";

  let { trackIds }: { trackIds: number[] } = $props();

  let all: TagInfo[] = $state([]);
  /** tag id -> how many of the selected songs have it. */
  let counts: Map<number, number> = $state(new Map());
  let input = $state("");
  let busy = $state(false);

  const total = $derived(trackIds.length);
  const chips = $derived(
    all
      .filter((t) => (counts.get(t.id) ?? 0) > 0)
      .map((t) => ({ tag: t, some: (counts.get(t.id) ?? 0) < total })),
  );
  const options = $derived(all.filter((t) => (counts.get(t.id) ?? 0) < total));

  async function load() {
    try {
      const [tags, per] = await Promise.all([mytagsList(), mytagsForTracks(trackIds)]);
      const c = new Map<number, number>();
      for (const t of per) for (const id of t.tag_ids) c.set(id, (c.get(id) ?? 0) + 1);
      all = tags;
      counts = c;
    } catch (e) {
      flash(`Couldn't read the tags: ${e}`, 10000);
    }
  }
  onMount(load);

  async function change(add: number[], remove: number[]) {
    busy = true;
    try {
      await mytagsSet(trackIds, add, remove);
      window.dispatchEvent(new Event("krate:libraries-changed"));
    } catch (e) {
      flash(`Couldn't change the tags: ${e}`, 10000);
    } finally {
      await load();
      busy = false;
    }
  }

  async function add() {
    const name = input.trim();
    if (!name || busy) return;
    input = "";
    const existing = all.find((t) => t.name.toLowerCase() === name.toLowerCase());
    try {
      const tag = existing ?? (await mytagsCreate(name));
      await change([tag.id], []);
    } catch (e) {
      flash(`Couldn't make the tag: ${e}`, 10000);
    }
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      void add();
    }
  }
</script>

<div class="row">
  <span class="label">Tags</span>
  <div class="chips">
    {#each chips as c (c.tag.id)}
      <span class="chip" class:some={c.some} title={c.some ? "Only some of the selected songs have this tag" : ""}>
        {c.tag.name}{#if c.some}<em>some</em>{/if}
        <button type="button" aria-label="Remove {c.tag.name}" disabled={busy} onclick={() => change([], [c.tag.id])}>✕</button>
      </span>
    {/each}
    <input
      type="text"
      list="edit-tags-options"
      placeholder="Add a tag…"
      bind:value={input}
      onkeydown={key}
      onchange={() => void add()}
    />
    <datalist id="edit-tags-options">
      {#each options as t (t.id)}<option value={t.name}></option>{/each}
    </datalist>
  </div>
  <p class="hint">Tags are saved at once</p>
</div>

<style>
  .row {
    margin: 12px 0;
  }
  .label {
    display: block;
    margin-bottom: 3px;
    font-size: 12px;
    color: var(--muted);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 4px 2px 8px;
    border: 1px solid var(--border);
    border-radius: 10px;
    font-size: 12px;
    color: var(--text);
  }
  .chip.some {
    opacity: 0.55;
    border-style: dashed;
  }
  em {
    font-style: normal;
    font-size: 10px;
    color: var(--muted);
  }
  .chip button {
    border: none;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 11px;
    padding: 0 3px;
  }
  input {
    flex: 1;
    min-width: 120px;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }
  input:focus {
    outline: none;
    border-color: var(--accent);
  }
  .hint {
    margin: 3px 0 0;
    font-size: 11px;
    color: var(--muted);
  }
</style>
