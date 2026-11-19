<script lang="ts">
  // Check USB stick: read-only check of a DJ stick's export(s) and files,
  // plus deleting junk that's always safe to remove.
  import { isCancelled, track, trackRead } from "$lib/status.svelte";
  import { onDestroy, onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import {
    usbCheck,
    usbRemoveJunk,
    usbSticks,
    type FormatDifferences,
    type JunkKind,
    type RekordboxFormats,
    type Stick,
    type UsbReport,
  } from "$lib/features/tidy/api";
  import HealthReportView from "./HealthReportView.svelte";

  let sticks: Stick[] = $state([]);
  let root: string | null = $state(null);
  let report: UsbReport | null = $state(null);
  const diff = $derived.by(() => report?.rekordbox_formats.differences ?? null);

  function formatsLabel(f: RekordboxFormats): string {
    if (f.onelibrary && f.device_library) return "for newer and older players";
    if (f.onelibrary) return "for newer players only (no database for older players)";
    return "for older players only (no database for newer players)";
  }

  function sameFormats(d: FormatDifferences): boolean {
    return (
      d.playlists_only_in_onelibrary.length === 0 &&
      d.playlists_only_in_device_library.length === 0 &&
      d.playlists_different.length === 0 &&
      d.files_only_in_onelibrary === 0 &&
      d.files_only_in_device_library === 0
    );
  }
  let running = $state(false);
  let progress = $state({ stage: "", done: 0, total: 0 });
  let error = $state("");
  let notice = $state("");
  let removing = $state(false);
  let chosen: Set<JunkKind> = $state(new Set(["apple_double", "ds_store"]));

  async function refresh() {
    sticks = await usbSticks().catch(() => []);
    if (!sticks.some((s) => s.root === root)) root = sticks[0]?.root ?? null;
  }
  onMount(refresh);

  let unlisten: UnlistenFn | null = null;
  listen<{ stage: string; done: number; total: number }>("usb-progress", (e) => (progress = e.payload)).then((u) => (unlisten = u));
  onDestroy(() => unlisten?.());

  $effect(() => {
    void root;
    report = null;
    notice = "";
  });

  async function run() {
    if (!root) return;
    running = true;
    error = "";
    notice = "";
    progress = { stage: "", done: 0, total: 0 };
    try {
      report = await trackRead("Checking USB stick…", usbCheck(root));
    } catch (e) {
      if (!isCancelled(e)) error = String(e);
    } finally {
      running = false;
    }
  }

  const junkInfo: Record<JunkKind, [string, string]> = {
    apple_double: ["macOS “._” files", "Finder metadata macOS writes next to files on FAT32/exFAT sticks. Players can mistake them for tracks."],
    ds_store: ["“.DS_Store” files", "Finder window settings. Useless on a DJ stick."],
    export_lock: ["Leftover export lock", "Rekordbox leaves this behind when an export is interrupted; it can make the next export or a player think the stick is busy. Only removed while Rekordbox is closed."],
  };
  const kb = (n: number) => (n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);
  // (A helper, since TypeScript narrows `$state(null)` to `never` here.)
  const kindsOf = (r: UsbReport | null) => (r ? (Object.keys(r.junk) as JunkKind[]) : []);
  const junkKinds = $derived(kindsOf(report));
  const toRemove = $derived(junkKinds.filter((k) => chosen.has(k)));

  function toggle(k: JunkKind) {
    const next = new Set(chosen);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    chosen = next;
  }

  async function removeJunk() {
    if (!root || !report) return;
    const n = toRemove.reduce((sum, k) => sum + (report?.junk[k]?.files ?? 0), 0);
    const ok = await ask(
      `${n} junk file${n === 1 ? "" : "s"} will be deleted from “${report.name}”. Your tracks, playlists and the export itself aren't touched.`,
      { title: "Delete junk files?", kind: "warning", okLabel: "Delete" },
    );
    if (!ok) return;
    removing = true;
    error = "";
    try {
      const r = await track("Deleting junk files…", usbRemoveJunk(root, toRemove));
      notice = `Deleted ${r.files} file${r.files === 1 ? "" : "s"} (${kb(r.bytes)}).`;
      if (r.failed.length) error = `Couldn't delete: ${r.failed.map(([p, why]) => `${p} (${why})`).join("; ")}`;
      await run();
    } catch (e) {
      error = String(e);
    } finally {
      removing = false;
    }
  }
</script>

<div class="usb">
  <div class="top">
    {#if sticks.length === 0}
      <span class="muted">No DJ USB stick found. Plug one in (with a Rekordbox export or Engine DJ library), then</span>
      <button class="secondary" onclick={refresh}>Look again</button>
    {:else}
      <label>
        Stick
        <select bind:value={root}>
          {#each sticks as s (s.root)}
            <option value={s.root}>{s.name} ({[s.rekordbox && "Rekordbox", s.engine && "Engine DJ"].filter(Boolean).join(" + ")})</option>
          {/each}
        </select>
      </label>
      <button class="secondary" onclick={refresh} title="Look for sticks again">↻</button>
      <button class="primary" onclick={run} disabled={running || !root}>{report ? "Check again" : "Check stick"}</button>
      {#if running}
        <span class="muted">
          {progress.total ? `Checking ${progress.stage === "engine" ? "Engine DJ" : "Rekordbox"} tracks… ${progress.done} / ${progress.total}` : "Reading the stick…"}
        </span>
      {:else if !report}
        <span class="muted">Reads the stick (nothing is changed) and reports what can break imports on players.</span>
      {/if}
    {/if}
  </div>

  {#if error}<p class="banner error">{error}</p>{/if}
  {#if notice}<p class="banner ok">{notice}</p>{/if}

  {#if report}
    <section class="summary">
      <dl>
        <dt>File system</dt>
        <dd>{report.filesystem ?? "unknown"}{#if !report.filesystem_note && report.filesystem} <span class="good">✓</span>{/if}</dd>
        {#if report.rekordbox}
          <dt>Rekordbox</dt>
          <dd>
            {#if report.rekordbox.error}couldn't read the export: {report.rekordbox.error}{:else}{report.rekordbox.tracks} tracks · {formatsLabel(report.rekordbox_formats)}{/if}
          </dd>
        {/if}
        {#if report.engine}
          <dt>Engine DJ</dt>
          <dd>{#if report.engine.error}couldn't read the library: {report.engine.error}{:else}{report.engine.tracks} tracks{/if}</dd>
        {/if}
      </dl>
      {#if report.filesystem_note}<p class="banner warn">{report.filesystem_note}</p>{/if}
      {#if diff && !sameFormats(diff)}
        <div class="banner warn">
          <p>
            The stick's two Rekordbox databases differ, so newer players (CDJ-3000X, XDJ-AZ, OPUS-QUAD) and older
            ones (CDJ-2000NXS2, XDJ-XZ, CDJ-3000 before firmware 3.30) show different things. Exporting again from
            Rekordbox 7.2.11 or newer writes both.
          </p>
          <ul>
            {#each diff.playlists_only_in_device_library as p (p)}<li>Only on older players: {p}</li>{/each}
            {#each diff.playlists_only_in_onelibrary as p (p)}<li>Only on newer players: {p}</li>{/each}
            {#each diff.playlists_different as p (p)}<li>Different tracks: {p}</li>{/each}
            {#if diff.files_only_in_device_library}<li>{diff.files_only_in_device_library} tracks only on older players</li>{/if}
            {#if diff.files_only_in_onelibrary}<li>{diff.files_only_in_onelibrary} tracks only on newer players</li>{/if}
          </ul>
        </div>
      {/if}
    </section>

    <h2>Junk files</h2>
    {#if junkKinds.length === 0}
      <p class="muted">None. <span class="good">✓</span></p>
    {:else}
      <div class="junk">
        {#each junkKinds as k (k)}
          {@const c = report.junk[k]}
          <label class="junk-row">
            <input type="checkbox" checked={chosen.has(k)} onchange={() => toggle(k)} />
            <span>
              <b>{junkInfo[k][0]}</b> <span class="count">{c?.files} · {kb(c?.bytes ?? 0)}</span>
              <span class="desc">{junkInfo[k][1]}</span>
            </span>
          </label>
        {/each}
        <button class="primary" onclick={removeJunk} disabled={removing || toRemove.length === 0}>
          {removing ? "Deleting…" : "Delete selected junk"}
        </button>
      </div>
    {/if}

    {#if report.rekordbox?.health}
      <h2>Rekordbox export · tracks</h2>
      <p class="hint">
        “#” is the position in the export: players import in this order, and some stop at a track they can't handle. Fix
        problems in your Rekordbox library on this computer, then export to the stick again.
      </p>
      <HealthReportView report={report.rekordbox.health} />
    {/if}
    {#if report.engine?.health}
      <h2>Engine DJ library · tracks</h2>
      <p class="hint">Fix problems in Engine DJ on this computer, then sync the stick again.</p>
      <HealthReportView report={report.engine.health} />
    {/if}
  {/if}
</div>

<style>
  .usb {
    font-size: 13px;
    max-width: 980px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 14px;
    flex-wrap: wrap;
  }
  select {
    margin-left: 6px;
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 5px 8px;
    font: inherit;
  }
  h2 {
    font-size: 14px;
    margin: 22px 0 8px;
  }
  .summary {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 10px 14px;
  }
  dl {
    display: grid;
    grid-template-columns: 110px 1fr;
    gap: 4px 12px;
    margin: 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
  }
  .good {
    color: var(--ok);
  }
  .junk {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 6px 14px 12px;
  }
  .junk-row {
    display: grid;
    grid-template-columns: 22px 1fr;
    gap: 6px;
    padding: 6px 0;
    cursor: pointer;
  }
  .count {
    color: var(--muted);
    margin-left: 6px;
    font-size: 12px;
  }
  .desc {
    display: block;
    color: var(--muted);
    font-size: 12px;
    margin-top: 1px;
  }
  .hint,
  .muted {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    margin: 0 0 8px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 7px 14px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
  }
  .secondary {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 6px;
    padding: 5px 10px;
    font: inherit;
    cursor: pointer;
  }
  .banner {
    padding: 8px 12px;
    border-radius: 6px;
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
  }
  .banner.ok {
    background: var(--ok-bg);
  }
  .banner.warn {
    background: var(--warn-bg);
    border: 1px solid var(--warn-border);
    color: var(--warn-text);
    margin: 10px 0 0;
  }
  .banner p {
    margin: 0;
  }
  .banner ul {
    margin: 6px 0 0;
    padding-left: 1.2em;
  }
</style>
