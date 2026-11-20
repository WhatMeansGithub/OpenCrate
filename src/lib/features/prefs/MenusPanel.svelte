<script lang="ts">
  // The browse menus a player shows from a stick, as in Rekordbox's
  // preferences: Category and Sort (an active list in order, an inactive
  // one), the default right-hand Column and the Color names. Edited here,
  // written to both of the stick's formats on Save (Rekordbox closed).
  import { ask } from "@tauri-apps/plugin-dialog";
  import { flash, track } from "$lib/status.svelte";
  import { prefsMenusRead, prefsMenusWrite, type MenuEntry, type Menus } from "./api";

  interface Props {
    stick: string;
    stickName: string;
    /** "CATEGORY", "SORT", "COLUMN" or "COLOR". */
    page: string;
  }
  let { stick, stickName, page }: Props = $props();

  let saved = $state<Menus | null>(null);
  let draft = $state<Menus | null>(null);
  let error = $state("");
  let busy = $state(false);
  /** The selected entry of the open list. */
  let picked = $state<number | null>(null);

  const changed = $derived(saved !== null && draft !== null && JSON.stringify(normalised(saved)) !== JSON.stringify(normalised(draft)));

  /** The order a stick can hold: active as given, inactive by id. */
  function normalised(m: Menus): Menus {
    const fix = (list: MenuEntry[]) => [...list.filter((e) => e.visible), ...list.filter((e) => !e.visible).sort((a, b) => a.id - b.id)];
    return { ...m, categories: fix(m.categories), sorts: fix(m.sorts), colors: [...m.colors].sort((a, b) => a.id - b.id) };
  }

  async function load() {
    error = "";
    picked = null;
    saved = draft = null;
    try {
      const m = await prefsMenusRead(stick);
      saved = m;
      draft = structuredClone(m);
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    void stick;
    void load();
  });

  const listKey = $derived(page === "SORT" ? "sorts" : "categories");
  const list = $derived(draft ? draft[listKey] : []);
  const active = $derived(list.filter((e) => e.visible));
  const inactive = $derived(list.filter((e) => !e.visible));
  const pickedEntry = $derived(list.find((e) => e.id === picked) ?? null);

  function update(next: MenuEntry[]) {
    if (draft) draft = { ...draft, [listKey]: next };
  }
  function activate() {
    const e = pickedEntry;
    if (!e || e.visible) return;
    // Last in the active list.
    update([...active, { ...e, visible: true }, ...inactive.filter((x) => x.id !== e.id)]);
  }
  function deactivate() {
    const e = pickedEntry;
    if (!e || !e.visible || e.locked) return;
    update([...active.filter((x) => x.id !== e.id), ...inactive, { ...e, visible: false }]);
  }
  function move(by: number) {
    const e = pickedEntry;
    if (!e || !e.visible) return;
    const at = active.findIndex((x) => x.id === e.id);
    const to = at + by;
    if (to < 0 || to >= active.length) return;
    const next = [...active];
    [next[at], next[to]] = [next[to], next[at]];
    update([...next, ...inactive]);
  }

  function setColumn(value: string) {
    if (draft) draft = { ...draft, right_column: value === "" ? null : Number(value) };
  }
  function setColor(id: number, name: string) {
    if (draft) draft = { ...draft, colors: draft.colors.map((c) => (c.id === id ? { ...c, name } : c)) };
  }

  async function save() {
    if (!draft) return;
    const ok = await ask(`Write these menus to ${stickName}? Both of the stick's Rekordbox databases are changed (backed up first). Rekordbox must be closed.`, {
      title: "Save the stick's menus?",
      okLabel: "Save",
    });
    if (!ok) return;
    busy = true;
    error = "";
    try {
      await track("Saving the stick's menus…", prefsMenusWrite(stick, draft));
      flash(`Saved the menus to ${stickName}. The old files are backed up.`, 6000);
      await load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="menus">
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if draft}
    <div class="bar">
      <span class="muted">Changes go to both of the stick's formats, so older and newer players agree.</span>
      <span class="grow"></span>
      <button class="primary" onclick={save} disabled={busy || !changed}>Save</button>
      <button class="secondary" onclick={() => saved && (draft = structuredClone(saved))} disabled={busy || !changed}>Discard</button>
    </div>

    {#if page === "CATEGORY" || page === "SORT"}
      <div class="lists">
        <div class="col">
          <h3>Inactive {page === "SORT" ? "sort options" : "categories"}</h3>
          <div class="box">
            {#each inactive as e (e.id)}
              <button class="item" class:sel={picked === e.id} onclick={() => (picked = e.id)} ondblclick={() => { picked = e.id; activate(); }}>{e.name}</button>
            {/each}
          </div>
        </div>
        <div class="mid">
          <button onclick={activate} disabled={busy || !pickedEntry || pickedEntry.visible} title="Make active" aria-label="Make active">→</button>
          <button onclick={deactivate} disabled={busy || !pickedEntry || !pickedEntry.visible || pickedEntry.locked} title="Make inactive" aria-label="Make inactive">←</button>
        </div>
        <div class="col">
          <h3>Active {page === "SORT" ? "sort options" : "categories"}</h3>
          <div class="box">
            {#each active as e (e.id)}
              <button class="item" class:sel={picked === e.id} class:locked={e.locked} onclick={() => (picked = e.id)} title={e.locked ? "Rekordbox keeps this one on" : ""}>{e.name}</button>
            {/each}
          </div>
          <div class="updown">
            <button onclick={() => move(-1)} disabled={busy || !pickedEntry?.visible}>Up</button>
            <button onclick={() => move(1)} disabled={busy || !pickedEntry?.visible}>Down</button>
          </div>
        </div>
      </div>
    {:else if page === "COLUMN"}
      <h3>Default right column</h3>
      <p class="muted">The item a player shows next to the track name in its list.</p>
      <select value={draft.right_column === null ? "" : String(draft.right_column)} onchange={(e) => setColumn(e.currentTarget.value)} disabled={busy}>
        <option value="">Not specified</option>
        {#each draft.sorts.filter((s) => !s.locked).sort((a, b) => a.name.localeCompare(b.name)) as s (s.id)}
          <option value={String(s.id)}>{s.name}</option>
        {/each}
      </select>
      <p class="muted small">Only the newer format (the one CDJ-3000 and newer players read) holds this setting; older players ignore it.</p>
    {:else}
      <h3>Color comment names</h3>
      <p class="muted">The names a player shows for the eight track colours.</p>
      {#each draft.colors as c (c.id)}
        <label class="color">
          <span class="swatch" style:background={["#ff007f", "#ff0000", "#ffa500", "#ffff00", "#00c800", "#25fde9", "#0000ff", "#660099"][c.id - 1]}></span>
          <input value={c.name} maxlength="24" oninput={(e) => setColor(c.id, e.currentTarget.value)} disabled={busy} />
        </label>
      {/each}
    {/if}
  {:else if !error}
    <p class="muted">Reading the stick's menus…</p>
  {/if}
</div>

<style>
  .menus {
    padding: 4px 0 24px;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 0;
    font-size: 13px;
  }
  .grow {
    flex: 1;
  }
  h3 {
    margin: 14px 0 6px;
    font-size: 12px;
    letter-spacing: 0.06em;
    color: var(--accent);
  }
  .lists {
    display: flex;
    gap: 14px;
    align-items: flex-start;
  }
  .col {
    flex: 1;
    max-width: 330px;
  }
  .box {
    height: 340px;
    overflow-y: auto;
    background: var(--panel);
    border: 1px solid var(--border);
  }
  .item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 6px 10px;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .item:hover:not(.sel) {
    background: var(--hover);
  }
  .item.sel {
    background: var(--accent-solid);
    color: var(--accent-text);
  }
  .item.locked:not(.sel) {
    color: var(--muted);
  }
  .mid {
    display: flex;
    flex-direction: column;
    gap: 8px;
    justify-content: center;
    align-self: center;
  }
  .updown {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
  .color {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 6px 0;
  }
  .swatch {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    flex: none;
  }
  .color input {
    width: 260px;
  }
  .small {
    font-size: 12px;
  }
</style>
