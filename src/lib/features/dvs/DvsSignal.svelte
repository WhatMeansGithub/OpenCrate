<script lang="ts">
  // One deck's input on the settings page: scope, level and what is decoded.
  import type { DvsStatus } from "./api";
  import { STATE_TEXT, speedText } from "./store.svelte";

  let { info }: { info: DvsStatus["decks"][number] | undefined } = $props();
  const signal = $derived(info?.signal ?? null);

  // -60 dB (left) to 0 dB; the decoder reads nothing under -45.
  const FLOOR = -60;
  const share = (db: number) => Math.min(1, Math.max(0, (db - FLOOR) / -FLOOR));
  const clipping = $derived((signal?.peak ?? 0) >= 0.99);

  let canvas: HTMLCanvasElement | undefined = $state();
  $effect(() => {
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const size = canvas.width;
    const css = getComputedStyle(canvas);
    ctx.clearRect(0, 0, size, size);
    ctx.fillStyle = css.getPropertyValue("--border");
    ctx.fillRect(size / 2, 0, 1, size);
    ctx.fillRect(0, size / 2, size, 1);
    ctx.fillStyle = css.getPropertyValue("--accent");
    // Scaled to the loudest point, so a quiet signal still shows its shape.
    const points = signal?.scope ?? [];
    const most = points.reduce((m, [l, r]) => Math.max(m, Math.abs(l), Math.abs(r)), 0.01);
    const k = (size / 2 - 4) / most;
    for (const [l, r] of points) ctx.fillRect(size / 2 + l * k - 1, size / 2 - r * k - 1, 2, 2);
  });

  const position = $derived.by(() => {
    const ms = signal?.record_ms;
    if (ms === null || ms === undefined) return "–";
    const s = Math.max(0, ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  });

  const hint = $derived.by(() => {
    if (info?.problem) return info.problem;
    if (!signal) return "";
    if (signal.silent) return "Only silence arrives. Check that the player is playing, the mixer sends this channel to the computer, and OpenCrate may use the microphone.";
    if (signal.level_db < -45) return "Too quiet to read. Check the channel pair and the line/phono setting, or raise the gain.";
    if (clipping) return "The input is clipping: lower the gain or the level at the mixer.";
    if (signal.speed < -0.5) return "Playing backwards? If the player is going forwards, turn on Swap left and right.";
    if (Math.abs(signal.speed) > 0.5 && signal.quality < 0.2) return "Speed but no position: check the format and side, and that key lock is off on the player.";
    return "";
  });
</script>

<div class="signal">
  <canvas bind:this={canvas} width="120" height="120" aria-label="Signal scope: a good signal draws a ring"></canvas>
  <div class="readings">
    <div class="meter" role="meter" aria-label="Input level" aria-valuemin={FLOOR} aria-valuemax="0" aria-valuenow={Math.round(signal?.level_db ?? FLOOR)}>
      <span class="fill" class:bad={clipping} style="width: {share(signal?.level_db ?? FLOOR) * 100}%"></span>
      <span class="floor" style="left: {share(-45) * 100}%"></span>
    </div>
    <dl>
      <dt>Level</dt>
      <dd>{signal && signal.level_db > -120 ? `${signal.level_db.toFixed(0)} dB` : "–"}</dd>
      <dt>Status</dt>
      <dd>{signal ? STATE_TEXT[signal.state] : "–"}</dd>
      <dt>Speed</dt>
      <dd>{signal ? speedText(signal.speed) : "–"}</dd>
      <dt>Position</dt>
      <dd>{position}</dd>
      <dt>Quality</dt>
      <dd>{signal ? `${Math.round(signal.quality * 100)} %` : "–"}</dd>
    </dl>
    <p class="hint">{hint}</p>
  </div>
</div>

<style>
  .signal {
    display: flex;
    gap: 14px;
    margin-top: 10px;
  }
  canvas {
    flex: none;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 4px;
  }
  .readings {
    flex: 1;
    min-width: 0;
  }
  .meter {
    position: relative;
    height: 8px;
    max-width: 320px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 4px;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--ok);
    border-radius: 4px;
  }
  .fill.bad {
    background: var(--danger);
  }
  .floor {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 2px;
    background: var(--muted);
  }
  dl {
    display: grid;
    grid-template-columns: auto 90px auto 90px;
    gap: 3px 10px;
    margin: 8px 0 0;
    font-variant-numeric: tabular-nums;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
  }
  .hint {
    color: var(--muted);
    margin: 8px 0 0;
    /* Room for two lines, so the page doesn't jump as hints come and go. */
    min-height: 2.9em;
    line-height: 1.45;
  }
</style>
