<script lang="ts">
  // A track's overview waveform in the track list, either faint behind the
  // title or in its own column. `heights` is the overall shape (0-255 per
  // value, from the DJ app's analysis or OpenCrate's own); `bands` the same
  // in three frequency bands, one after the other (low, mid, high) - when a
  // track has them the Tri-band and RGB looks use them, else it stays
  // blue. "full" mirrors the shape around the middle, "half" lets it rise
  // from the bottom.
  import type { ListWaveShape, WaveformStyle } from "$lib/api";
  import { WAVE_BLUE, WAVE_RGB_WEIGHT, WAVE_TRI } from "$lib/waveformColors";

  interface Props {
    heights: number[] | null;
    bands?: number[] | null;
    style: WaveformStyle;
    shape: ListWaveShape;
    /** Drawn faintly (behind the title) rather than at full strength. */
    faint?: boolean;
  }
  let { heights, bands = null, style, shape, faint = false }: Props = $props();

  let canvas: HTMLCanvasElement | undefined = $state();
  let size = $state({ w: 0, h: 0 });

  // Follow the cell's size.
  $effect(() => {
    if (!canvas) return;
    const el = canvas;
    const measure = () => (size = { w: el.clientWidth, h: el.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  });

  $effect(() => {
    const el = canvas;
    if (!el || size.w < 2 || size.h < 2) return;
    const ratio = window.devicePixelRatio || 1;
    const w = Math.round(size.w * ratio);
    const h = Math.round(size.h * ratio);
    if (el.width !== w) el.width = w;
    if (el.height !== h) el.height = h;
    const ctx = el.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, w, h);
    draw(ctx, w, h);
  });

  const BANDS_OK = $derived(bands !== null && heights !== null && bands.length === heights.length * 3);

  function draw(ctx: CanvasRenderingContext2D, w: number, h: number) {
    const n = heights?.length ?? 0;
    if (n === 0 || !heights) return;
    const useBands = style !== "blue" && BANDS_OK && bands;
    const full = shape === "full";
    const mid = full ? h / 2 : h;
    const half = full ? h / 2 - 1 : h - 1;
    const colW = w / n;
    for (let i = 0; i < n; i++) {
      const x = Math.floor(i * colW);
      const bw = Math.max(1, Math.ceil((i + 1) * colW) - x);
      const bar = (level: number) => {
        const hgt = (level / 255) * half;
        if (hgt < 0.5) return;
        if (full) ctx.fillRect(x, mid - hgt, bw, hgt * 2);
        else ctx.fillRect(x, h - hgt, bw, hgt);
      };
      if (!useBands) {
        ctx.fillStyle = WAVE_BLUE;
        bar(heights[i]);
        continue;
      }
      const low = bands[i];
      const mids = bands[n + i];
      const high = bands[2 * n + i];
      if (style === "triband") {
        // Bass behind, highs in front.
        ctx.fillStyle = WAVE_TRI[0];
        bar(low);
        ctx.fillStyle = WAVE_TRI[1];
        bar(mids);
        ctx.fillStyle = WAVE_TRI[2];
        bar(high);
      } else {
        // RGB: one colour per column (red = bass, green = mids, blue = highs).
        const r = low * WAVE_RGB_WEIGHT[0];
        const g = mids * WAVE_RGB_WEIGHT[1];
        const b = high * WAVE_RGB_WEIGHT[2];
        const top = Math.max(r, g, b, 1e-6);
        ctx.fillStyle = `rgb(${((r / top) * 255) | 0},${((g / top) * 255) | 0},${((b / top) * 255) | 0})`;
        bar(Math.max(low, mids, high));
      }
    }
  }
</script>

<canvas bind:this={canvas} class="wave" class:faint aria-hidden="true"></canvas>

<style>
  .wave {
    position: absolute;
    inset: 3px 4px;
    width: calc(100% - 8px);
    height: calc(100% - 6px);
    pointer-events: none;
  }
  .faint {
    opacity: 0.22;
  }
</style>
