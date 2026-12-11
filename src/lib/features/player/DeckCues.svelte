<script lang="ts">
  // The track's cues and saved loops in time order (CUES button): click
  // one to go there, type to name it, click the colour to change it, × to
  // delete it. "Save loop" keeps the deck's current loop with the track.
  // Changes are saved in OpenCrate, then into the DJ library on their own
  // (libraryEdits.ts).
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { onMount } from "svelte";
  import { getSettings } from "$lib/api";
  import type { Cue, Loop, Rgb } from "$lib/features/player/api";
  import {
    CUE_COLORS,
    callCue,
    callLoop,
    decks,
    deleteCue,
    deleteLoop,
    loopBeatsOf,
    beatsLabel,
    loopSaved,
    renameCue,
    renameLoop,
    saveLoop,
    setCueColor,
    setLoopColor,
  } from "./playback.svelte";

  interface Props {
    deck: number;
  }
  let { deck }: Props = $props();
  const d = $derived(decks[deck]);
  const track = $derived(d.loaded?.track ?? null);

  type Row = { kind: "cue"; cue: Cue; at: number } | { kind: "loop"; loop: Loop; at: number };
  // Settings → Library "cue types": which rows to show (display only).
  let cueTypes = $state("both");
  onMount(() => void getSettings().then((s) => (cueTypes = s.cue_types)).catch(() => {}));
  const shown = (slot: number | null) => cueTypes === "both" || (cueTypes === "hot" ? slot !== null : slot === null);
  const rows = $derived.by<Row[]>(() => {
    if (!track) return [];
    const out: Row[] = [
      ...track.cues.filter((c) => shown(c.slot)).map((cue) => ({ kind: "cue" as const, cue, at: cue.position_ms })),
      ...track.loops.filter((l) => shown(l.slot)).map((loop) => ({ kind: "loop" as const, loop, at: loop.start_ms })),
    ];
    return out.sort((a, b) => a.at - b.at);
  });
  const saved = $derived((d.loop, d.editRev, loopSaved(deck)));

  const letter = (slot: number) => String.fromCharCode(65 + slot);
  const rgb = (c: Rgb | null, fallback: string) => (c ? `rgb(${c.r},${c.g},${c.b})` : fallback);

  function fmt(ms: number) {
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  }

  /** What the row is: hot cue A-H, memory cue, or a loop (Rekordbox hot
   * loops sit on a hot cue pad, Engine has 8 loop pads). */
  function label(r: Row): { tag: string; title: string } {
    if (r.kind === "cue") {
      return r.cue.slot === null
        ? { tag: "MEM", title: "Memory cue" }
        : { tag: letter(r.cue.slot), title: `Hot cue ${letter(r.cue.slot)}` };
    }
    const slot = r.loop.slot;
    if (slot === null) return { tag: "LOOP", title: "Saved loop" };
    return track?.source_kind === "engine_dj"
      ? { tag: `L${slot + 1}`, title: `Loop pad ${slot + 1}` }
      : { tag: `${letter(slot)} ⟳`, title: `Hot loop ${letter(slot)}` };
  }

  function length(l: Loop): string {
    const beats = loopBeatsOf(deck, { start: l.start_ms, end: l.end_ms });
    if (beats !== null && beats > 0) return `${beatsLabel(beats)} beat${beats > 1 ? "s" : ""}`;
    return `${((l.end_ms - l.start_ms) / 1000).toFixed(2)} s`;
  }

  function go(r: Row) {
    if (r.kind === "cue") void callCue(deck, r.cue);
    else void callLoop(deck, r.loop);
  }

  function rename(r: Row, name: string) {
    const now = r.kind === "cue" ? r.cue.name : r.loop.name;
    if (name.trim() === now) return;
    if (r.kind === "cue") renameCue(deck, r.cue, name.trim());
    else renameLoop(deck, r.loop, name.trim());
  }

  function remove(r: Row) {
    if (r.kind === "cue") deleteCue(deck, r.cue);
    else deleteLoop(deck, r.loop);
  }

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  function colorMenu(e: MouseEvent, r: Row) {
    const b = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      x: b.left,
      y: b.bottom + 4,
      items: CUE_COLORS.map((c) => ({
        label: c.name,
        action: () => (r.kind === "cue" ? setCueColor(deck, r.cue, c.color) : setLoopColor(deck, r.loop, c.color)),
      })),
    };
  }

  function key(e: KeyboardEvent) {
    const input = e.currentTarget as HTMLInputElement;
    if (e.key === "Enter") input.blur();
    if (e.key === "Escape") {
      input.value = input.defaultValue;
      input.blur();
    }
  }
</script>

<div class="cues" role="group" aria-label="Cues and loops">
  <div class="head">
    <span class="label">CUES & LOOPS</span>
    <span class="muted small">
      {rows.length === 0 ? "None yet: set hot cues on the pads, MEMORY stores a memory cue" : "Click one to go there, type to name it"}
    </span>
    <button
      class="save"
      disabled={!d.loop || saved}
      onclick={() => saveLoop(deck)}
      title={!d.loop ? "Set a loop first (IN / OUT or auto loop)" : saved ? "This loop is saved" : "Keep the deck's loop with the track"}
    >
      {saved ? "Loop saved" : "Save loop"}
    </button>
    <button class="done" onclick={() => (d.cueList = false)}>Done</button>
  </div>
  {#if rows.length}
    <div class="list">
      {#each rows as r, i (i)}
        {@const l = label(r)}
        {@const name = r.kind === "cue" ? r.cue.name : r.loop.name}
        {@const color = r.kind === "cue" ? r.cue.color : r.loop.color}
        <div class="row">
          <button
            class="swatch"
            style:--c={rgb(color, r.kind === "loop" ? "#ffb454" : r.kind === "cue" && r.cue.slot === null ? "#ff5050" : "#3ddc84")}
            onclick={(e) => colorMenu(e, r)}
            title="Change the colour"
            aria-label="Change the colour"
          ></button>
          <button class="go" onclick={() => go(r)} title="{l.title}: go there{r.kind === 'loop' ? ' and loop it' : ''}">
            <span class="tag" class:loop={r.kind === "loop"}>{l.tag}</span>
            <span class="t">{fmt(r.at)}</span>
            {#if r.kind === "loop"}<span class="muted len">{length(r.loop)}</span>{/if}
          </button>
          <input
            class="name"
            value={name}
            placeholder="Name"
            maxlength="64"
            spellcheck="false"
            aria-label="{l.title} name"
            onkeydown={key}
            onchange={(e) => rename(r, e.currentTarget.value)}
          />
          <button class="del" onclick={() => remove(r)} title="Delete" aria-label="Delete {l.title}">×</button>
        </div>
      {/each}
    </div>
  {/if}
  {#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
</div>

<style>
  .cues {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    container-type: inline-size;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 28px;
  }
  .label {
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.05em;
    color: var(--muted);
    flex: none;
  }
  .head .muted {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 11px;
  }
  .list {
    max-height: 148px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 6px;
    height: 26px;
  }
  .row + .row {
    border-top: 1px solid color-mix(in srgb, var(--border) 60%, transparent);
  }
  .row:hover {
    background: var(--hover);
  }
  button {
    font: inherit;
    cursor: pointer;
    color: var(--text);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .head button {
    height: 24px;
    padding: 0 9px;
    font-size: 11px;
    border-radius: var(--pb-radius);
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    flex: none;
  }
  .save:not(:disabled) {
    color: #3ddc84;
    border-color: #3ddc84;
  }
  .swatch {
    width: 14px;
    height: 14px;
    flex: none;
    padding: 0;
    border-radius: 3px;
    border: 1px solid color-mix(in srgb, var(--c) 70%, #000);
    background: var(--c);
  }
  .go {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    width: 190px;
    padding: 0;
    border: none;
    background: none;
    text-align: left;
    font-variant-numeric: tabular-nums;
    font-size: 12px;
  }
  .go:hover .t {
    text-decoration: underline;
  }
  .tag {
    min-width: 38px;
    font-size: 10px;
    font-weight: 700;
    color: var(--muted);
  }
  .tag.loop {
    color: #ffb454;
  }
  .len {
    font-size: 11px;
  }
  .name {
    flex: 1;
    min-width: 0;
    width: 0;
    height: 20px;
    padding: 0 6px;
    font: inherit;
    font-size: 12px;
    color: var(--text);
    background: transparent;
    border: 1px solid transparent;
    border-radius: 4px;
  }
  .name:hover,
  .name:focus {
    border-color: var(--border);
    background: var(--panel);
    outline: none;
  }
  .del {
    flex: none;
    width: 22px;
    height: 20px;
    padding: 0;
    border: none;
    background: none;
    color: var(--muted);
    font-size: 15px;
    border-radius: 4px;
  }
  .del:hover {
    color: var(--danger);
    background: var(--hover);
  }
  /* A narrow deck (two or four decks): drop the hint and the loop length. */
  @container (width < 360px) {
    .head .muted,
    .len {
      display: none;
    }
    .head .label {
      margin-right: auto;
    }
    .go {
      width: auto;
      gap: 4px;
    }
    .tag {
      min-width: 28px;
    }
    .row {
      gap: 4px;
      padding: 2px 3px;
    }
  }
  @container (width < 220px) {
    .head .label {
      display: none;
    }
    .head {
      justify-content: flex-end;
      gap: 4px;
    }
    .tag {
      min-width: 22px;
    }
    .del {
      width: 16px;
    }
    .go .t {
      font-size: 11px;
    }
  }
</style>
