<script lang="ts">
  // A deck's beatmatching tools: sync / master, a phase meter against the
  // master, nudge (hold), the tempo fader, keylock and key shift / key sync.
  import { decks, nudge, syncButton, setKeyShift, setKeySync, setKeylock, setMaster, setSync, setTempo, setTempoRange, soundingKey, view } from "./playback.svelte";
  import { formatKey } from "./keys";
  import { displayKey } from "$lib/keyNotation";
  import { ui } from "$lib/ui.svelte";
  import PitchFader from "./PitchFader.svelte";

  interface Props {
    deck: number;
    /** Two-deck layout: show sync, master and the phase meter. */
    mixing?: boolean;
    /** Placed inside the deck's main control row (one-deck layout). */
    inline?: boolean;
    /** Narrow decks split the row: "sync" is sync, master and the phase
     * meter; "tempo" everything else. */
    part?: "all" | "sync" | "tempo";
    /** With "tempo": three short rows instead of two. */
    tiny?: boolean;
  }
  let { deck, mixing = false, inline = false, part = "all", tiny = false }: Props = $props();
  const d = $derived(decks[deck]);
  const isMaster = $derived(view.master === deck);
  const following = $derived(d.sync && !isMaster);
  const pct = $derived((d.tempo - 1) * 100);
  const key = $derived(soundingKey(deck));

  // Phase against the master: where this deck's beat falls within the
  // master's beat (-0.5..0.5), from the last poll.
  const phase = $derived.by(() => {
    const m = view.master;
    if (m === null || m === deck) return null;
    const o = decks[m];
    const mine = d.loaded?.track.bpm;
    const theirs = o.loaded?.track.bpm;
    if (d.beat === null || o.beat === null || !mine || !theirs) return null;
    const ratio = (mine * d.tempo) / (theirs * o.tempo);
    const k = [0.5, 1, 2].reduce((a, b) => (Math.abs(Math.log(b / ratio)) < Math.abs(Math.log(a / ratio)) ? b : a));
    const x = d.beat - o.beat * k;
    return x - Math.round(x);
  });

  const ranges = [8, 16, 50];
  function nextRange() {
    void setTempoRange(deck, ranges[(ranges.indexOf(d.tempoRange) + 1) % ranges.length]);
  }
  const signed = (n: number, digits = 2) => `${n >= 0 ? "+" : "−"}${Math.abs(n).toFixed(digits)}`;

  function hold(direction: number) {
    return {
      onpointerdown: (e: PointerEvent) => {
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
        nudge(deck, direction);
      },
      onpointerup: () => nudge(deck, 0),
      onpointercancel: () => nudge(deck, 0),
    };
  }
</script>

<div class="mix" class:inline class:split={part === "sync"} class:rows={part === "tempo"} class:tiny>
  {#if mixing && part !== "tempo"}
    <button
      class="tog sync"
      class:on={d.sync}
      disabled={!d.loaded}
      onclick={(e) => syncButton(deck, e.shiftKey)}
      title={view.syncButton === "shift" ? "Sync: match the master deck. Shift+click switches sync off" : "Sync: match the master deck's tempo and lock onto its beats (Settings → Player & mixer: bar, beat or tempo only)"}
    >
      SYNC
    </button>
    <button
      class="tog master"
      class:on={isMaster}
      disabled={!d.loaded}
      onclick={() => setMaster(isMaster ? null : deck)}
      title="Make this the tempo master that synced decks follow"
    >
      MASTER
    </button>
    <div
      class="phase"
      class:locked={phase !== null && Math.abs(phase) < 0.02}
      title={phase === null ? "Phase against the master (needs beatgrids on both decks)" : `Beats ${phase > 0 ? "ahead of" : "behind"} the master by ${Math.abs(phase * 100).toFixed(0)}% of a beat`}
      aria-label="Phase meter"
    >
      <span class="mid"></span>
      {#if phase !== null}<span class="dot" style="left: {50 + phase * 100}%"></span>{/if}
    </div>
  {/if}

  {#if part !== "sync"}
  <div class="captioned">
    <div class="nudge" role="group" aria-label="Pitch bend">
      <button {...hold(-1)} class:on={d.nudging === -1} disabled={!d.loaded} title="Pitch bend: slow down 4 % while held" aria-label="Bend slower">
        <svg viewBox="0 0 12 10" width="12" height="10" aria-hidden="true"><path d="M6 1 L1 5 L6 9 Z M11 1 L6 5 L11 9 Z" fill="currentColor" /></svg>
      </button>
      <button {...hold(1)} class:on={d.nudging === 1} disabled={!d.loaded} title="Pitch bend: speed up 4 % while held" aria-label="Bend faster">
        <svg viewBox="0 0 12 10" width="12" height="10" aria-hidden="true"><path d="M1 1 L6 5 L1 9 Z M6 1 L11 5 L6 9 Z" fill="currentColor" /></svg>
      </button>
    </div>
    <span class="caption bend"><span>SLOW</span><span>FAST</span></span>
  </div>

  <div class="captioned tempo">
    <PitchFader
      value={pct}
      range={d.tempoRange}
      disabled={!d.loaded || following}
      title={following ? "Synced: the tempo follows the master" : "Tempo: drag (Shift for fine), scroll or arrow keys; double-click for 0 %"}
      onchange={(p) => setTempo(deck, 1 + p / 100)}
    />
    <span class="caption"><span>TEMPO</span><span class="pct" class:zero={Math.abs(pct) < 0.005}>{signed(pct)}%</span></span>
  </div>
  <button class="range" onclick={nextRange} title="Tempo fader range: ±8, ±16 or ±50 %">±{d.tempoRange}%</button>

  <button
    class="tog"
    class:on={d.keylock}
    disabled={!d.loaded}
    onclick={() => setKeylock(deck, !d.keylock)}
    title="Master Tempo (keylock): changing the tempo keeps the key"
  >
    MT
  </button>
  <div class="key" role="group" aria-label="Key">
    <button class="step" disabled={!d.loaded || d.keySync} onclick={() => setKeyShift(deck, d.keyShift - 1)} title="Key down a semitone" aria-label="Key down">−</button>
    <span class="keyname" class:shifted={d.keyShift !== 0} title={d.keyShift ? `Shifted ${signed(d.keyShift, 0)} semitones (click to reset)` : "Key"}>
      <button class="plain" disabled={!d.keyShift || d.keySync} onclick={() => setKeyShift(deck, 0)}>
        {key ? displayKey(formatKey(key), ui.keyNotation) : "–"}{#if d.keyShift}<sup>{signed(d.keyShift, 0)}</sup>{/if}
      </button>
    </span>
    <button class="step" disabled={!d.loaded || d.keySync} onclick={() => setKeyShift(deck, d.keyShift + 1)} title="Key up a semitone" aria-label="Key up">+</button>
  </div>
  {#if mixing}
    <button
      class="tog keysync"
      class:on={d.keySync}
      disabled={!d.loaded}
      onclick={() => setKeySync(deck, !d.keySync)}
      title="Key sync: shift the key to fit the master deck's (turns Master Tempo on)"
    >
      KEY SYNC
    </button>
  {/if}
  {#if part === "tempo"}
    <span class="break"></span>
    {#if tiny}<span class="break second"></span>{/if}
  {/if}
  {/if}
</div>

<style>
  .mix {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    min-width: 0;
    font-size: 12px;
  }
  /* In the deck's control row: take the free space, set off from the
     transport buttons by a thin divider. */
  .mix.inline {
    flex: 1 1 360px;
    flex-wrap: nowrap;
    margin-left: 6px;
    padding-left: 12px;
    border-left: 1px solid var(--border);
  }
  /* Beside CUE and play: stays together on one line. */
  .mix.split {
    flex-wrap: nowrap;
    gap: 4px;
  }
  .split .phase {
    width: 34px;
    flex: 0 1 34px;
    min-width: 16px;
  }
  .split .tog {
    padding: 0 5px;
  }
  .mix.inline .tempo {
    min-width: 120px;
  }
  button {
    font: inherit;
    border-radius: var(--pb-radius);
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--pb-bg);
    box-shadow: var(--pb-depth);
    color: var(--text);
    flex: none;
  }
  button:not(:disabled):active {
    box-shadow: var(--pb-pressed);
    transform: translateY(1px);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .tog {
    height: 24px;
    padding: 0 7px;
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.03em;
  }
  .tog.on {
    background: var(--accent-solid);
    border-color: var(--accent-solid-border);
    color: var(--accent-text);
  }
  .master.on {
    background: #ffb454;
    border-color: #ffb454;
    color: #000;
  }
  .phase {
    position: relative;
    width: 56px;
    height: 10px;
    flex: none;
    border-radius: 3px;
    background: var(--bg);
    border: 1px solid var(--border);
    overflow: hidden;
  }
  .phase .mid {
    position: absolute;
    left: 50%;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--muted);
  }
  .phase .dot {
    position: absolute;
    top: 1px;
    width: 6px;
    height: 6px;
    margin-left: -3px;
    border-radius: 50%;
    background: #ffb454;
  }
  .phase.locked .dot {
    background: var(--ok);
  }
  .nudge {
    display: flex;
    gap: 2px;
  }
  .nudge button {
    width: 30px;
    height: 24px;
    display: flex;
    align-items: center;
    justify-content: center;
    touch-action: none;
  }
  /* Controls with a small label underneath, like the EQ knobs. */
  .captioned {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 1px;
  }
  .caption {
    display: flex;
    justify-content: space-between;
    gap: 4px;
    font-size: 8px;
    letter-spacing: 0.06em;
    color: var(--muted);
    line-height: 10px;
  }
  .nudge button.on {
    background: var(--accent-bg);
  }
  .tempo {
    flex: 1;
    /* Narrower, the fader would overlap its neighbours: wrap instead. */
    min-width: 90px;
    max-width: 240px;
  }
  .caption.bend {
    justify-content: space-around;
  }
  .tempo .caption {
    padding: 0 13px;
  }
  .pct {
    font-size: 10px;
    letter-spacing: 0;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .pct.zero {
    color: #3ddc84;
  }
  .range {
    height: 20px;
    padding: 0 5px;
    font-size: 10px;
    color: var(--muted);
  }
  .key {
    display: flex;
    align-items: center;
    gap: 1px;
  }
  .step {
    width: 18px;
    height: 20px;
    padding: 0;
    font-size: 12px;
    line-height: 1;
  }
  .keyname {
    min-width: 40px;
    text-align: center;
  }
  .plain {
    border: none;
    background: none;
    box-shadow: none;
    padding: 0 2px;
    font-variant-numeric: tabular-nums;
  }
  .plain:disabled {
    opacity: 1;
  }
  .keyname.shifted .plain {
    color: var(--accent);
    font-weight: 700;
  }
  sup {
    font-size: 8px;
  }
  .muted {
    color: var(--muted);
  }
  /* A narrow deck's tempo page, full width: pitch bend, fader and range on
     one row; Master Tempo, key and key sync on the other. */
  .mix.rows {
    gap: 3px;
    column-gap: 4px;
    align-content: space-between;
    height: 100%;
  }
  /* Only the percentage under the fader, tucked in; no other captions. */
  .rows .captioned:not(.tempo) .caption,
  .rows .tempo .caption > span:first-child {
    display: none;
  }
  .rows .captioned {
    justify-content: center;
    gap: 0;
  }
  /* The fader's scale and cap are drawn for 30px: pull them in. */
  .rows .tempo :global(.tick) {
    box-shadow: 0 14px 0 var(--muted);
  }
  .rows .tempo :global(.cap) {
    height: 20px;
    margin-top: -10px;
  }
  .rows .tempo :global(.line) {
    height: 16px;
  }
  .rows .tempo :global(.ridge) {
    height: 11px;
  }
  .rows.tiny .tempo :global(.tick) {
    box-shadow: 0 10px 0 var(--muted);
  }
  .rows.tiny .tempo :global(.cap) {
    height: 16px;
    margin-top: -8px;
  }
  .rows.tiny .tempo :global(.line) {
    height: 12px;
  }
  .rows.tiny .tempo :global(.ridge) {
    height: 8px;
  }
  .rows .tempo .caption {
    justify-content: center;
    margin-top: 0;
    padding: 0;
  }
  .rows .nudge button {
    width: 28px;
    height: 25px;
  }
  .rows .captioned {
    order: 1;
  }
  .rows .tempo {
    order: 2;
    flex: 1 1 60px;
    min-width: 0;
    max-width: none;
  }
  .rows .tempo :global(.fader) {
    flex: none;
    min-width: 0;
    max-width: none;
    height: 22px;
  }
  .rows .range {
    order: 3;
    height: 25px;
  }
  .break {
    flex-basis: 100%;
    height: 0;
    order: 4;
    margin-top: -3px;
  }
  .rows > .tog,
  .rows > .key {
    order: 5;
    height: 25px;
  }
  .rows .step {
    height: 25px;
  }
  .rows > .tog {
    flex: 1 0 auto;
    padding: 0 4px;
  }
  .rows > .tog.keysync {
    flex-grow: 2;
  }
  .rows .key {
    flex: 1 0 auto;
    justify-content: center;
  }
  .rows .keyname {
    min-width: 28px;
  }
  /* Small window: the fader and bend; Master Tempo and key; key sync and range. */
  .rows.tiny .nudge button {
    width: 20px;
    height: 22px;
  }
  .rows.tiny .tempo :global(.fader) {
    height: 18px;
  }
  .rows.tiny .range,
  .rows.tiny > .tog,
  .rows.tiny .step {
    height: 22px;
  }
  .rows.tiny .tempo :global(.end) {
    display: none;
  }
  .rows.tiny .range {
    order: 7;
  }
  .rows.tiny .break:not(.second) {
    order: 3;
  }
  .rows.tiny .break.second {
    order: 6;
  }
  .rows.tiny > .tog.keysync {
    order: 7;
  }
  .rows.tiny .step {
    width: 16px;
  }
  .rows.tiny .keyname {
    min-width: 24px;
  }
  /* Narrow decks (the container is DeckPanel's .main): tighten the row so it
     stays on one line. */
  @container (width < 600px) {
    .mix:not(.inline) {
      column-gap: 4px;
    }
    .phase {
      width: 40px;
    }
    /* Two decks beside the mixer: all the tools on one row, KEY SYNC too. */
    .mix:not(.inline, .split, .rows) {
      flex-wrap: nowrap;
    }
    .mix:not(.inline, .split, .rows) .tempo .caption {
      justify-content: center;
      padding: 0;
    }
    .mix:not(.inline, .split, .rows) .tempo .caption > span:first-child {
      display: none;
    }
    .mix:not(.inline, .split, .rows) .tog {
      padding: 0 4px;
    }
    .mix:not(.inline, .split, .rows) .tempo {
      min-width: 56px;
    }
    .mix:not(.inline, .split, .rows) .phase {
      width: 32px;
      flex: 0 1 32px;
      min-width: 20px;
    }
  }
</style>
