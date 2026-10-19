<script lang="ts">
  // A deck's beatmatching tools: sync / master, a phase meter against the
  // master, nudge (hold), the tempo fader, keylock and key shift / key sync.
  import { decks, nudge, setKeyShift, setKeySync, setKeylock, setMaster, setSync, setTempo, soundingKey, view } from "./playback.svelte";
  import { formatKey } from "./keys";

  interface Props {
    deck: number;
    /** Two-deck layout: show sync, master and the phase meter. */
    mixing?: boolean;
  }
  let { deck, mixing = false }: Props = $props();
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
    d.tempoRange = ranges[(ranges.indexOf(d.tempoRange) + 1) % ranges.length];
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

<div class="mix">
  {#if mixing}
    <button
      class="tog sync"
      class:on={d.sync}
      disabled={!d.loaded}
      onclick={() => setSync(deck, !d.sync)}
      title="Beat sync: match the master deck's tempo and lock onto its beats"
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

  <div class="nudge" role="group" aria-label="Nudge">
    <button {...hold(-1)} class:on={d.nudging === -1} disabled={!d.loaded} title="Nudge: slow down while held" aria-label="Nudge slower">
      ◀
    </button>
    <button {...hold(1)} class:on={d.nudging === 1} disabled={!d.loaded} title="Nudge: speed up while held" aria-label="Nudge faster">
      ▶
    </button>
  </div>

  <label class="tempo" title={following ? "Synced: the tempo follows the master" : "Tempo (double-click to reset)"}>
    <span class="muted">Tempo</span>
    <input
      type="range"
      min={-d.tempoRange}
      max={d.tempoRange}
      step="0.01"
      value={pct}
      disabled={!d.loaded || following}
      oninput={(e) => setTempo(deck, 1 + +e.currentTarget.value / 100)}
      ondblclick={() => setTempo(deck, 1)}
    />
    <span class="pct">{signed(pct)}%</span>
  </label>
  <button class="range" onclick={nextRange} title="Tempo fader range">±{d.tempoRange}</button>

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
        {key ? formatKey(key) : "–"}{#if d.keyShift}<sup>{signed(d.keyShift, 0)}</sup>{/if}
      </button>
    </span>
    <button class="step" disabled={!d.loaded || d.keySync} onclick={() => setKeyShift(deck, d.keyShift + 1)} title="Key up a semitone" aria-label="Key up">+</button>
  </div>
  {#if mixing}
    <button
      class="tog"
      class:on={d.keySync}
      disabled={!d.loaded}
      onclick={() => setKeySync(deck, !d.keySync)}
      title="Key sync: shift the key to fit the master deck's (turns Master Tempo on)"
    >
      KEY SYNC
    </button>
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
  button {
    font: inherit;
    border-radius: 5px;
    cursor: pointer;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    flex: none;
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
    background: var(--accent);
    border-color: var(--accent);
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
    border-radius: 5px;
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
    width: 24px;
    height: 24px;
    font-size: 9px;
    touch-action: none;
  }
  .nudge button.on {
    background: var(--accent-bg);
  }
  .tempo {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    flex: 1;
  }
  .tempo input {
    flex: 1;
    min-width: 50px;
    max-width: 160px;
  }
  .pct {
    flex: none;
    width: 56px;
    text-align: right;
    font-variant-numeric: tabular-nums;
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
</style>
