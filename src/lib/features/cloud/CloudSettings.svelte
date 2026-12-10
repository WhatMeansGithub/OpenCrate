<script lang="ts">
  // Settings → Cloud: where the backups go, what is in them, and the list of
  // backups to restore or delete.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open as pickFolder } from "@tauri-apps/plugin-dialog";
  import { ask } from "$lib/dialog.svelte";
  import { relaunch } from "@tauri-apps/plugin-process";
  import type { SettingsPageProps } from "$lib/features/types";
  import { isCancelled, setActivityText, track, trackRead } from "$lib/status.svelte";
  import * as api from "./api";
  import { kinds } from "./kinds";
  import ServicePicker from "./ServicePicker.svelte";
  import { cloud, refreshStatus } from "./state.svelte";

  let {}: SettingsPageProps = $props();

  let view = $state<api.CloudView | null>(null);
  let items = $state<api.Item[] | null>(null);
  let services = $state<api.Services | null>(null);
  let listing = $state<api.Listing | null>(null);
  let listError = $state("");
  let loading = $state(false);
  let startupNote = $state<string | null>(null);
  let error = $state("");
  let space = $state<api.Space | null>(null);

  const size = (bytes: number) =>
    bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : bytes >= 1e6 ? `${Math.round(bytes / 1e6)} MB` : `${Math.max(1, Math.round(bytes / 1e3))} KB`;
  const when = (unix: number) => new Date(unix * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

  /** The chosen service, when the backups don't go to a folder. */
  const remote = $derived(view?.destination?.kind === "rclone" ? (view.destination.remote as api.Service) : null);
  const service = $derived(services?.services.find((s) => s.id === remote));
  /** What picking "no app needed" starts with. */
  const firstService = $derived(services?.services.find((s) => s.connected)?.id ?? "dropbox");
  /** Ready to back up: a destination that can be used. */
  const ready = $derived(view?.destination?.kind === "folder" || !!service?.connected);

  async function load() {
    view = await api.cloudGet();
    services = await api.cloudServices();
    refreshStatus(0);
    loadSpace();
  }

  /** How much room is left where the backups go, in the background. */
  function loadSpace() {
    space = null;
    if (!view?.destination) return;
    api.cloudSpace()
      .then((s) => (space = s))
      // Not connected or unplugged: the list of backups says so.
      .catch(() => {});
  }

  const musicSize = $derived(items?.find((i) => i.kind === "music")?.size ?? 0);
  /** Only before the music is there: afterwards only what's new is sent. */
  const wontFit = $derived(
    !!view?.include.music &&
      space?.free != null &&
      musicSize > space.free &&
      !cloud.status?.music_backed_up,
  );

  async function setAuto(on: boolean) {
    if (cloud.status) cloud.status.auto = on;
    try {
      await api.cloudSetAuto(on);
    } catch (e) {
      error = String(e);
    }
    refreshStatus(0);
  }

  async function loadList() {
    if (!ready || loading) return;
    loading = true;
    listError = "";
    try {
      listing = await trackRead("Reading cloud backups…", api.cloudBackups(), () => void api.cloudStop("list"));
    } catch (e) {
      listing = null;
      if (!isCancelled(e)) listError = String(e);
    } finally {
      loading = false;
    }
  }

  onMount(async () => {
    api.cloudStartupNote()
      .then((n) => (startupNote = n))
      .catch(() => {});
    try {
      await load();
      api.cloudItems()
        .then((i) => (items = i))
        .catch((e) => (error = String(e)));
      await loadList();
    } catch (e) {
      error = String(e);
    }
  });

  /** Run a task: remember it, show it in the status bar, report errors. */
  async function run(task: string, text: string, work: () => Promise<string>, stop: api.Task | null) {
    if (cloud.busy) return;
    cloud.busy = task;
    cloud.note = "";
    error = "";
    const unlisten = await listen<string>("cloud-progress", (e) => setActivityText(`${e.payload}…`));
    try {
      cloud.note = await track(text, work(), stop && (() => void api.cloudStop(stop)));
    } catch (e) {
      error = String(e);
    } finally {
      unlisten();
      cloud.busy = "";
    }
  }

  async function setDestination(destination: api.Destination) {
    error = "";
    moved = false;
    listing = null;
    listError = "";
    try {
      await api.cloudSetDestination(destination);
      await load();
      await loadList();
    } catch (e) {
      error = String(e);
    }
  }

  const choose = (id: api.Service) => setDestination({ kind: "rclone", remote: id });

  /** A service was connected or disconnected: show what is there now. */
  async function connectionChanged() {
    listing = null;
    listError = "";
    await load();
    await loadList();
  }

  async function pickDestination() {
    const picked = await pickFolder({ title: "Choose a folder for cloud backups", directory: true });
    if (typeof picked === "string") await setDestination({ kind: "folder", path: picked });
    // The radio buttons show what is saved, also after a cancelled picker.
    else await load().catch(() => {});
  }

  async function include(choice: keyof api.Choices, on: boolean) {
    if (!view) return;
    view.include = { ...view.include, [choice]: on };
    try {
      await api.cloudSetInclude(view.include);
    } catch (e) {
      error = String(e);
    }
  }

  const backUp = () =>
    run(
      "backup",
      "Backing up…",
      async () => {
        const done = await api.cloudBackupNow();
        void loadList();
        refreshStatus(0);
        loadSpace();
        const left = done.skipped.length ? `, but not: ${done.skipped.join(", ")}` : "";
        // iCloud takes the copies in at once and uploads them later, if at all.
        return done.not_uploaded
          ? `Copied to iCloud Drive${left}. It isn't uploaded yet.`
          : `Backed up${left}.`;
      },
      "backup",
    );

  async function restore(backup: api.CloudBackup, part: api.CloudBackup["parts"][number]) {
    const from = `${backup.device_name}, ${when(backup.created_at)}`;
    const what: Record<api.Kind, string> = {
      opencrate: `OpenCrate's library will be replaced with the one from ${from} when you next start OpenCrate. Anything changed in OpenCrate since then won't be in it. The current library is kept beside it, and this computer's sign-in tokens stay.\n\nSongs and libraries are remembered by where they were on that computer.`,
      rekordbox_db: `The Rekordbox library on this computer is replaced with the one from ${from}, and changes made since then are no longer in it. What it holds now is backed up first, so you can go back under Backups → Libraries. Close Rekordbox first.\n\n${part.source}`,
      engine_dj: `The Engine DJ library on this computer is replaced with the one from ${from}, and changes made since then are no longer in it. What it holds now is backed up first, so you can go back under Backups → Libraries. Close Engine DJ first.\n\n${part.source}`,
      traktor: `The Traktor collection on this computer is replaced with the one from ${from}, and changes made since then are no longer in it. What it holds now is backed up first, so you can go back under Backups → Libraries. Close Traktor first.\n\n${part.source}`,
      music: `Music files from ${from} that are missing here are copied back. Files already on this computer are left as they are.`,
      rekordbox_analysis: `Rekordbox's analysis files are set back to how they were (${from}). Close Rekordbox first. Files that differ are copied aside before they are replaced, and none are deleted.\n\n${part.source}`,
    };
    const ok = await ask(what[part.kind], { title: `Restore ${kinds[part.kind].name}?`, kind: "warning", okLabel: "Restore" });
    if (!ok) return;
    await run(
      "restore",
      "Downloading the backup…",
      async () => {
        const message = await api.cloudRestore(backup.id, part.kind);
        // A restored DJ library is read again.
        window.dispatchEvent(new Event("krate:library-restored"));
        await load();
        return message;
      },
      "restore",
    );
  }

  async function remove(backup: api.CloudBackup) {
    const ok = await ask(`Delete the cloud backup from ${backup.device_name}, ${when(backup.created_at)}? This can't be undone.`, {
      title: "Delete cloud backup?",
      kind: "warning",
      okLabel: "Delete",
    });
    if (!ok) return;
    await run(
      "delete",
      "Deleting the cloud backup…",
      async () => {
        await api.cloudDeleteBackup(backup.id);
        void loadList();
        return "Deleted.";
      },
      null,
    );
  }

  const placeName = (d: api.Destination) =>
    d.kind === "folder" ? d.path : (services?.services.find((s) => s.id === d.remote)?.name ?? d.remote);

  /** Everything arrived: deleting the old copies can be offered. */
  let moved = $state(false);

  const moveBackups = () =>
    run(
      "move",
      "Moving cloud backups…",
      async () => {
        const done = await api.cloudMove();
        moved = done.complete;
        void loadList();
        refreshStatus(0);
        loadSpace();
        const there = done.copied.length + done.already_there.length;
        if (done.complete) return `All ${there} ${there === 1 ? "backup is" : "backups are"} at the new place.`;
        const left = done.failed.length + done.not_done.length;
        const why =
          done.ended?.kind === "stopped" ? "Stopped." : (done.ended && "reason" in done.ended && done.ended.reason) || done.failed[0]?.reason || "";
        return `${there} moved, ${left} not yet. ${why} Press Move again to carry on.`;
      },
      "move",
    );

  async function deleteOld() {
    if (!view?.previous) return;
    const ok = await ask(
      `Delete the backups in ${placeName(view.previous)}? Only backups that are checked to be complete at the new place are deleted. This can't be undone. Other computers still set to back up there lose their old backups too, if they were moved.`,
      { title: "Delete the old copies?", kind: "warning", okLabel: "Delete" },
    );
    if (!ok) return;
    await run(
      "move",
      "Deleting the old cloud backups…",
      async () => {
        const done = await api.cloudMoveDeleteOld();
        await load();
        if (done.kept.length) return `${done.deleted.length} deleted; ${done.kept.length} kept: ${done.kept[0].reason}`;
        moved = false;
        return done.stopped ? "Stopped. Press Delete again to finish." : "The old copies are deleted.";
      },
      "move",
    );
  }

  async function keepOld() {
    try {
      await api.cloudMoveForget();
      moved = false;
      await load();
    } catch (e) {
      error = String(e);
    }
  }

  async function cancelRestore() {
    try {
      await api.cloudCancelRestore();
      cloud.note = "";
      await load();
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>Cloud backup</h3>
<section>
  <p class="desc first">
    Keeps copies of your libraries and music somewhere other than this computer's drive. USB sticks aren't included. A backup
    that was interrupted carries on where it was: files already there aren't sent again.
  </p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if startupNote}<p class="desc">{startupNote}</p>{/if}
  {#if view?.restore_pending}
    <div class="update-row">
      <span>
        The library from {view.restore_pending.device_name}, {when(view.restore_pending.created_at)}, is restored when OpenCrate
        restarts.
      </span>
      <button class="secondary" onclick={() => relaunch()} disabled={!!cloud.busy}>Restart OpenCrate now</button>
      <button class="secondary" onclick={cancelRestore} disabled={!!cloud.busy}>Don't restore</button>
    </div>
  {/if}
</section>

{#if view}
  <h3>Where</h3>
  <section>
    <label class="option">
      <input type="radio" name="cloud-where" checked={view.destination?.kind === "folder"} disabled={!!cloud.busy} onchange={pickDestination} />
      <span>
        <b>A folder</b>
        <span class="desc">A folder that Dropbox, Google Drive, OneDrive or iCloud Drive keeps in step, or one on a network drive (NAS).</span>
      </span>
    </label>
    {#if view.destination?.kind === "folder"}
      <div class="update-row">
        <span class="muted small">{view.destination.path}</span>
        <button class="secondary" onclick={pickDestination} disabled={!!cloud.busy}>Change folder…</button>
      </div>
    {/if}
    <label class="option">
      <input type="radio" name="cloud-where" checked={!!remote} disabled={!!cloud.busy || !services} onchange={() => choose(firstService)} />
      <span>
        <b>A cloud service or server (no app needed)</b>
        <span class="desc">
          OpenCrate sends the files itself, with an optional module: Dropbox, OneDrive, Google Drive, pCloud, Box, or your own
          WebDAV, SFTP or S3 server.
        </span>
      </span>
    </label>
    {#if remote && services}
      <ServicePicker info={services} chosen={remote} forms onchoose={choose} onchanged={connectionChanged} />
    {/if}
    {#if view.previous && ready}
      <div class="update-row">
        <span>Your earlier backups are in {placeName(view.previous)}.</span>
        {#if moved}
          <button class="danger" onclick={deleteOld} disabled={!!cloud.busy}>Delete old copies…</button>
        {:else}
          <button class="secondary" onclick={moveBackups} disabled={!!cloud.busy}>Move them here</button>
        {/if}
        <button class="link" onclick={keepOld} disabled={!!cloud.busy}>Leave them there</button>
      </div>
    {/if}
  </section>

  <h3>What to back up</h3>
  <section>
    {#if !items}
      <p class="muted">Looking for libraries…</p>
    {:else}
      {#each items as item (item.kind)}
        {@const kind = kinds[item.kind]}
        <label class="option">
          <input
            type="checkbox"
            checked={item.path !== null && view.include[kind.choice]}
            disabled={item.path === null || !!cloud.busy}
            onchange={(e) => include(kind.choice, e.currentTarget.checked)}
          />
          <span>
            <b>{kind.name}</b>
            <span class="muted small">
              {#if item.path === null}
                not found on this computer
              {:else if item.count !== null}
                {item.count.toLocaleString()} {item.count === 1 ? "file" : "files"}, {size(item.size)}
              {:else}
                about {size(item.size)}
              {/if}
            </span>
            <span class="desc">{kind.hint}</span>
          </span>
        </label>
      {/each}
    {/if}
    {#if space?.free != null}
      <p class="desc">
        {size(space.free)} free
        {#if view.destination?.kind === "folder"}on the drive of that folder.{:else if service?.in_browser}in {service.name}.{:else}on
          the server.{/if}
        {#if space.service}Your {space.service} storage needs room too; OpenCrate can't see how much is left there.{/if}
      </p>
    {/if}
    {#if wontFit && space?.free != null}
      <p class="banner error">
        Your music ({size(musicSize)}) is bigger than the free space there ({size(space.free)}). The libraries are backed up first;
        music that doesn't fit is left out.
      </p>
    {/if}
    <p class="desc">Close Rekordbox, Engine DJ and Traktor first: an open one is left out of the backup.</p>
    <div class="update-row">
      <button class="primary" onclick={backUp} disabled={!ready || !items || !!cloud.busy}>Back up now</button>
      {#if cloud.note}<span>{cloud.note}</span>{/if}
    </div>
    {#each cloud.status?.notes ?? [] as note}<p class="desc">{note}</p>{/each}
    <label class="option">
      <input
        type="checkbox"
        checked={cloud.status?.auto ?? true}
        disabled={!cloud.status}
        onchange={(e) => setAuto(e.currentTarget.checked)}
      />
      <span>
        <b>Back up automatically</b>
        <span class="desc">
          When OpenCrate starts, and a few minutes after something changed, once a place is chosen. With no internet it waits
          until the next start. Music files join after you've pressed Back up now once with them ticked.
        </span>
      </span>
    </label>
  </section>

  {#if ready}
    <h3>Backups</h3>
    <section>
      <div class="update-row">
        <span class="muted small">
          In the {view.folder_name} folder. Each computer keeps its newest 5, the newest of each of the last 14 days that had one,
          and the newest 5 you made yourself.
        </span>
        <button class="secondary" onclick={loadList} disabled={loading || !!cloud.busy}>Refresh</button>
      </div>
      {#if listError}<p class="banner error">{listError}</p>{/if}
      {#if listing}
        {#if !listing.backups.length}<p class="desc">No backups yet.</p>{/if}
        {#if listing.unreadable}
          <p class="desc">
            {listing.unreadable} {listing.unreadable === 1 ? "backup" : "backups"} couldn't be read (not downloaded yet, damaged, or
            made by a newer OpenCrate).
          </p>
        {/if}
        <ul>
          {#each listing.backups as backup (backup.id)}
            <li>
              <div class="head">
                <span>
                  <b>{when(backup.created_at)}</b>
                  <span class="muted small">
                    {backup.device_name}{backup.device_id === view.device_id ? " (this computer)" : ""}
                  </span>
                </span>
                <button class="danger" onclick={() => remove(backup)} disabled={!!cloud.busy}>Delete</button>
              </div>
              {#each backup.parts as part (part.kind)}
                <div class="part-row">
                  <span title={part.source}>{kinds[part.kind].name} <span class="muted small">{size(part.size)}</span></span>
                  <button class="secondary compact" onclick={() => restore(backup, part)} disabled={!!cloud.busy}>Restore…</button>
                </div>
              {/each}
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}
{/if}

<style>
  ul {
    list-style: none;
    padding: 0;
    margin: 8px 0 0;
  }
  li {
    padding: 8px 0;
    border-top: 1px solid var(--border);
  }
  .head,
  .part-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 2px 0;
  }
  .part-row {
    padding-left: 12px;
  }
</style>
