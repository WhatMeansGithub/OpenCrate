<script lang="ts">
  // Files: check every audio file (read-only), then browse issues by type.
  import { onDestroy } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { healthCheck, type HealthReport, type Severity, type SourceSpec } from "$lib/api";

  interface Props {
    source: SourceSpec;
  }
  let { source }: Props = $props();

  let report: HealthReport | null = $state(null);
  let running = $state(false);
  let progress = $state({ done: 0, total: 0 });
  let error = $state("");
  let open: string | null = $state(null);

  let unlisten: UnlistenFn | null = null;
  listen<{ done: number; total: number }>("health-progress", (e) => (progress = e.payload)).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  $effect(() => {
    void source;
    report = null;
  });

  async function run() {
    running = true;
    error = "";
    progress = { done: 0, total: 0 };
    try {
      report = await healthCheck(source);
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
    }
  }

  // Plain-language name and explanation for each check.
  const info: Record<string, [string, string]> = {
    missing_file: ["Missing files", "The library points to a file that isn't there."],
    empty_file: ["Empty files", "The audio file is 0 bytes."],
    size_changed: ["Changed since import/export", "The file's size differs from what the library recorded: it was edited or replaced. Re-export USB sticks after fixing."],
    path_encoding: ["Accent encoding mismatch", "Accented characters are stored differently on disk than in the library. Fine on this Mac, but Linux-based players (e.g. Denon) won't find these on USB sticks."],
    apple_double: ["Hidden macOS ._ files", "macOS leaves '._' files next to tracks on FAT32/exFAT drives. Players can mistake them for audio."],
    risky_characters: ["Risky characters in file names", "Characters that FAT32 drives or players handle badly, including invisible ones."],
    long_path: ["Very long paths", "Some players and FAT32 tools struggle with long paths."],
    unsupported_format: ["Formats players don't support", "Most CDJs and Denon players can't play these."],
    high_resolution: ["High sample rate / bit depth", "Older players only play up to 48 kHz / 24-bit."],
    old_tag_version: ["Old ID3v2.2 tags", "A 20-year-old tag format some players choke on."],
    no_artwork: ["No artwork", "No embedded album art."],
    large_artwork: ["Large artwork", "Embedded art above 1500 px or 1 MB: wastes space and can slow players."],
    odd_artwork: ["Unusual artwork format", "PNG or CMYK artwork; some players only show standard JPEGs."],
    progressive_artwork: ["Progressive JPEG artwork", "A few older players don't show progressive JPEGs."],
    duplicate_entry: ["Listed more than once", "The same file appears several times in the library."],
    duplicate_track: ["Duplicate tracks", "The same track (artist, title, length) exists as separate files."],
    unreadable: ["Unreadable tags", "Krate couldn't parse the file's tags; they may be malformed."],
  };
  const severityOrder: Severity[] = ["error", "warning", "info"];
  const severityLabel: Record<Severity, string> = { error: "Problems", warning: "Warnings", info: "Good to know" };

  const groups = $derived.by(() => {
    if (!report) return [];
    const byKind = new Map<string, { severity: Severity; items: { display: string; location: string; detail: string }[] }>();
    for (const t of report.tracks)
      for (const i of t.issues) {
        const g = byKind.get(i.kind) ?? { severity: i.severity, items: [] };
        g.items.push({ display: t.display, location: t.location, detail: i.detail });
        byKind.set(i.kind, g);
      }
    return severityOrder.map((sev) => ({
      severity: sev,
      kinds: [...byKind.entries()].filter(([, g]) => g.severity === sev).sort((a, b) => b[1].items.length - a[1].items.length),
    }));
  });
</script>

<div class="health">
  <div class="top">
    <button class="primary" onclick={run} disabled={running}>{report ? "Check again" : "Check all files"}</button>
    {#if running}
      <span class="muted">Checking {progress.done.toLocaleString()} / {progress.total.toLocaleString()} files…</span>
    {:else if report}
      <span class="muted">{report.scanned.toLocaleString()} tracks checked · {report.tracks.length.toLocaleString()} with something to report</span>
    {:else}
      <span class="muted">Reads every audio file (nothing is changed) and reports problems that break tracks on players or USB sticks.</span>
    {/if}
  </div>
  {#if error}<p class="banner error">{error}</p>{/if}

  {#each groups as g (g.severity)}
    {#if g.kinds.length}
      <h3 class={g.severity}>{severityLabel[g.severity]}</h3>
      {#each g.kinds as [kind, data] (kind)}
        <div class="kind">
          <button class="kind-head" onclick={() => (open = open === kind ? null : kind)}>
            <span class="dot {g.severity}"></span>
            <span class="name">{info[kind]?.[0] ?? kind}</span>
            <span class="count">{data.items.length}</span>
            <span class="explain">{info[kind]?.[1] ?? ""}</span>
          </button>
          {#if open === kind}
            <ul>
              {#each data.items.slice(0, 500) as item}
                <li title={item.location}><b>{item.display}</b> <span class="muted">— {item.detail}</span></li>
              {/each}
              {#if data.items.length > 500}<li class="muted">…and {data.items.length - 500} more</li>{/if}
            </ul>
          {/if}
        </div>
      {/each}
    {/if}
  {/each}
</div>

<style>
  .health {
    font-size: 13px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 14px;
  }
  .primary {
    background: var(--accent);
    color: white;
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    cursor: pointer;
    flex: none;
  }
  .primary:disabled {
    opacity: 0.6;
  }
  .muted {
    color: var(--muted);
  }
  h3 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    margin: 18px 0 6px;
  }
  h3.error {
    color: var(--danger);
  }
  h3.warning {
    color: #ffb454;
  }
  h3.info {
    color: var(--muted);
  }
  .kind {
    border: 1px solid var(--border);
    border-radius: 8px;
    margin-bottom: 6px;
    background: var(--panel);
  }
  .kind-head {
    display: grid;
    grid-template-columns: 12px auto auto 1fr;
    align-items: center;
    gap: 10px;
    width: 100%;
    background: none;
    border: none;
    color: var(--text);
    font: inherit;
    text-align: left;
    padding: 9px 12px;
    cursor: pointer;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .dot.error {
    background: var(--danger);
  }
  .dot.warning {
    background: #ffb454;
  }
  .dot.info {
    background: var(--muted);
  }
  .name {
    font-weight: 600;
  }
  .count {
    background: var(--bg);
    border-radius: 9px;
    padding: 0 8px;
    font-size: 12px;
  }
  .explain {
    color: var(--muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  ul {
    margin: 0;
    padding: 0 12px 10px 34px;
    max-height: 320px;
    overflow-y: auto;
  }
  li {
    padding: 2px 0;
    word-break: break-word;
  }
  .banner.error {
    background: #3a1d1d;
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 6px;
  }
</style>
