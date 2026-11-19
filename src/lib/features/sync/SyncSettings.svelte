<script lang="ts">
  // Settings → Sync: how a change made in both libraries since the last
  // sync is settled, per kind of data.
  import { onMount } from "svelte";
  import { takeoverApply, takeoverStatus, type TakeoverLibrary, type TakeoverLibraryDone } from "$lib/features/sync/api";
  import { syncMirrorGet, syncMirrorSet, syncPullGet, syncPullSet, syncPushGet, syncPushSet, syncAutoGet, syncAutoSet, stickWaitGet, stickWaitSet, syncPrimaryGet, syncPrimarySet, syncRulesGet, syncRulesSet, type SyncRule, type SyncRules } from "$lib/features/sync/api";
  import { listSources, type Source, type SyncGroup } from "$lib/api";
  import type { SettingsPageProps } from "$lib/features/types";

  // The rules have their own commands; the shared settings aren't used.
  let {}: SettingsPageProps = $props();

  let rules: SyncRules | null = $state(null);
  let primary: number | null = $state(null);
  let auto = $state(false);
  let push = $state(true);
  let mirror = $state(false);
  let pull = $state(true);
  const inStep = $derived(push && pull && mirror);
  let waitForAnalysis = $state(true);
  let libraries: Source[] = $state([]);
  const primaryIsRekordbox = $derived(libraries.some((l) => l.id === primary && l.kind === "rekordbox_db"));
  let error = $state("");

  // OpenCrate as the main library (the takeover).
  let takeover: TakeoverLibrary[] = $state([]);
  let asking = $state(false);
  let running = $state(false);
  let takeoverDone: TakeoverLibraryDone[] | null = $state(null);
  const takenOver = $derived(takeover.length > 0 && takeover.every((l) => l.taken_over_at));

  async function runTakeover() {
    running = true;
    error = "";
    try {
      takeoverDone = await takeoverApply();
      takeover = await takeoverStatus();
      window.dispatchEvent(new Event("krate:libraries-changed"));
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
      asking = false;
    }
  }

  const groups: { id: SyncGroup; name: string }[] = [
    { id: "tags", name: "Track info (title, artist, album, …)" },
    { id: "rating", name: "Rating" },
    { id: "cues", name: "Cues" },
    { id: "loops", name: "Loops" },
    { id: "grid", name: "Beatgrid" },
  ];
  const choices: { id: SyncRule; name: string; only?: SyncGroup[] }[] = [
    { id: "newest", name: "Newest change wins (recommended)" },
    { id: "ask", name: "Ask me" },
    { id: "source", name: "The library I sync from wins" },
    { id: "target", name: "The library I sync into wins" },
    { id: "combine", name: "Keep both (add to free slots)", only: ["cues", "loops"] },
  ];

  onMount(async () => {
    try {
      rules = await syncRulesGet();
      primary = await syncPrimaryGet();
      auto = await syncAutoGet();
      push = await syncPushGet();
      mirror = await syncMirrorGet();
      pull = await syncPullGet();
      waitForAnalysis = await stickWaitGet();
      takeover = await takeoverStatus();
      libraries = (await listSources()).filter((s) => s.kind === "rekordbox_db" || s.kind === "engine_dj");
    } catch (e) {
      error = String(e);
    }
  });

  async function set(group: SyncGroup, rule: SyncRule) {
    if (!rules) return;
    const next = { ...rules, [group]: rule };
    try {
      await syncRulesSet(next);
      rules = next;
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>Main library</h3>
<section>
  <p class="desc first">
    OpenCrate can be your main library: it keeps a copy of everything in your Rekordbox and Engine DJ libraries and
    remembers which song is which. Your libraries aren't changed.
  </p>
  {#if takeover.length === 0}
    <p class="desc">No Rekordbox or Engine DJ library was found on this computer.</p>
  {:else}
    <label class="option">
      <input
        type="checkbox"
        checked={takenOver || asking}
        disabled={takenOver || running}
        onchange={(e) => {
          asking = e.currentTarget.checked;
        }}
      />
      <span>
        <b>Use OpenCrate as my main library</b>
        <span class="desc">
          {#each takeover as l (l.path)}
            {l.name}: {l.taken_over_at ? "taken over" : "not yet"}{l.identity ? ` (library ${l.identity.slice(0, 8)})` : ""}.
          {/each}
        </span>
      </span>
    </label>
    {#if asking && !running}
      <div class="ask">
        <p>
          <b>Use OpenCrate as your main library?</b> OpenCrate copies your whole Rekordbox and Engine DJ libraries (songs,
          playlists, cues, grids) into its own library and remembers which song is which. Your libraries aren't changed.
          Songs stay where their files are. Keeping the libraries in step with each other comes in a later version.
        </p>
        <button class="secondary" onclick={() => (asking = false)}>Cancel</button>
        <button class="primary" onclick={runTakeover}>Use OpenCrate as main library</button>
      </div>
    {/if}
    {#if takenOver && !asking && !running}
      <p class="desc">
        <button class="secondary" onclick={runTakeover}>Run again</button>
        Adds songs and links that are new since last time; nothing is removed.
      </p>
    {/if}
    {#if running}<p class="desc">Taking over… this can take a minute for a big library.</p>{/if}
    {#if takeoverDone}
      {#each takeoverDone as d (d.name)}
        <p class="desc">
          {d.name}: {d.report.imported.added} songs added, {d.report.linked} songs linked{d.report.unlinked.length
            ? `, ${d.report.unlinked.length} not linked (their file is missing, or they're not for certain the same song)`
            : ""}.
        </p>
      {/each}
    {/if}
  {/if}
</section>

<h3>Passing changes on</h3>
<section>
  <label class="option first">
    <input
      type="checkbox"
      checked={inStep}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await syncPushSet(on);
          await syncPullSet(on);
          await syncMirrorSet(on);
          push = pull = mirror = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Keep everything in step</b>
      <span class="desc">
        One switch for the three below: a change made in OpenCrate, Rekordbox or Engine DJ shows up in the other two, and
        deletions follow too. Untick it, or the single options, to keep your libraries apart and sync them by hand.
      </span>
    </span>
  </label>
  <label class="option">
    <input
      type="checkbox"
      checked={push}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await syncPushSet(on);
          push = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Pass OpenCrate's changes on to Rekordbox and Engine DJ</b>
      <span class="desc">
        After you use OpenCrate as your main library, playlist changes you make in OpenCrate (new playlists, renames, moves,
        songs added or removed) are written into Rekordbox and Engine DJ by themselves, with a backup first. If one of them
        is open, the change waits and is written when it closes. Songs that aren't in Rekordbox or Engine DJ yet are not
        added by this (use Sync → From OpenCrate).
      </span>
    </span>
  </label>
  <label class="option">
    <input
      type="checkbox"
      checked={pull}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await syncPullSet(on);
          pull = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Take changes made in Rekordbox and Engine DJ back into OpenCrate</b>
      <span class="desc">
        When you close Rekordbox or Engine DJ (and when OpenCrate starts), playlists, song order, star ratings, track info,
        cues, loops and beatgrids changed there are taken into OpenCrate, and from there into the other app. A change
        OpenCrate still has waiting for that song goes first. Songs you added there come in too.
      </span>
    </span>
  </label>
  <label class="option">
    <input
      type="checkbox"
      checked={mirror}
      disabled={!push}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await syncMirrorSet(on);
          mirror = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Mirror deletions too</b>
      <span class="desc">
        When you delete a playlist or folder in OpenCrate, it is deleted in Rekordbox and Engine DJ as well (with a backup
        first, and only once their app is closed). Off by default. Songs are never deleted from Rekordbox or Engine DJ, only
        playlists and folders.
      </span>
    </span>
  </label>
</section>

<h3>Primary library</h3>
<section>
  <p class="desc first">
    Edits you make in OpenCrate (such as ratings) go into the library you're viewing. In the primary library they also go
    straight into your other libraries. With none, the others catch up when you sync. Until you choose, Rekordbox is the
    primary library when you have both Rekordbox and Engine DJ.
  </p>
  <label class="row">
    <span>Primary library</span>
    <select
      value={primary === null ? "" : String(primary)}
      onchange={async (e) => {
        const v = e.currentTarget.value === "" ? null : Number(e.currentTarget.value);
        try {
          await syncPrimarySet(v);
          primary = v;
        } catch (err) {
          error = String(err);
        }
      }}
    >
      <option value="">None (sync by hand)</option>
      {#each libraries as l (l.id)}<option value={String(l.id)}>{l.name}</option>{/each}
    </select>
  </label>
  <label class="option">
    <input
      type="checkbox"
      checked={auto}
      disabled={!primaryIsRekordbox}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await syncAutoSet(on);
          auto = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Sync automatically when Rekordbox closes</b>
      <span class="desc">
        {#if primaryIsRekordbox}
          When you quit Rekordbox and its library changed, OpenCrate syncs it into Engine DJ (Merge, one way: changes made in
          Engine DJ wait for a manual sync), with the usual backup; Recent syncs can undo it. If Engine DJ is open, a track
          changed in both, more than 200 tracks would change, or the two were never synced by hand, OpenCrate tells you to
          open Sync instead.
        {:else}
          Choose Rekordbox as the primary library to use this.
        {/if}
      </span>
    </span>
  </label>
  <label class="option">
    <input
      type="checkbox"
      checked={waitForAnalysis}
      onchange={async (e) => {
        const on = e.currentTarget.checked;
        try {
          await stickWaitSet(on);
          waitForAnalysis = on;
        } catch (err) {
          error = String(err);
        }
      }}
    />
    <span>
      <b>Wait for analysis before exporting to a stick</b>
      <span class="desc">
        When songs in the playlists you export from OpenCrate haven't been analysed yet, Export analyses them first, so they
        go on the stick with a beatgrid. Off: the Preview only warns, and unanalysed songs go on without one. “Analyse now”
        in the Preview always works.
      </span>
    </span>
  </label>
</section>

<h3>When something changed in both libraries</h3>
<section>
  <p class="desc first">
    OpenCrate remembers what each library held after the last sync. If a track's info, cues or grid changed in both since
    then, this decides which version is kept. “Newest” (the default) uses the time each app last edited the track; when that's
    unknown, OpenCrate asks.
  </p>
  {#if error}<p class="desc">{error}</p>{/if}
  {#if rules}
    {#each groups as g (g.id)}
      <label class="row">
        <span>{g.name}</span>
        <select value={rules[g.id]} onchange={(e) => set(g.id, e.currentTarget.value as SyncRule)}>
          {#each choices.filter((c) => !c.only || c.only.includes(g.id)) as c (c.id)}
            <option value={c.id}>{c.name}</option>
          {/each}
        </select>
      </label>
    {/each}
  {/if}
</section>

<style>
  .ask {
    margin: 8px 0;
    padding: 10px 12px;
    border: 1px solid var(--border, #8884);
    border-radius: 4px;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin: 8px 0;
  }
</style>
