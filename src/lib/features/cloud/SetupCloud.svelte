<script lang="ts">
  // Setup step: whether and where to back up to the cloud. The full page
  // (backups, restore) is Settings → Cloud.
  import { onMount } from "svelte";
  import { open as pickFolder } from "@tauri-apps/plugin-dialog";
  import type { SetupStepProps } from "$lib/features/types";
  import * as api from "./api";
  import { kinds } from "./kinds";
  import ServicePicker from "./ServicePicker.svelte";
  import { refreshStatus } from "./state.svelte";

  let {}: SetupStepProps = $props();

  let view = $state<api.CloudView | null>(null);
  let services = $state<api.Services | null>(null);
  let auto = $state(true);
  let error = $state("");

  const order: api.Kind[] = ["opencrate", "rekordbox_db", "rekordbox_analysis", "engine_dj", "traktor", "music"];

  async function load() {
    view = await api.cloudGet();
    services = await api.cloudServices();
  }

  /** The chosen service, when the backups don't go to a folder. */
  const remote = $derived(view?.destination?.kind === "rclone" ? (view.destination.remote as api.Service) : null);
  /** What picking "no app needed" starts with. */
  const firstService = $derived(services?.services.find((s) => s.connected)?.id ?? "dropbox");
  const chooseService = (id: api.Service) => choose({ kind: "rclone", remote: id });

  async function attempt(work: () => Promise<unknown>) {
    error = "";
    try {
      await work();
    } catch (e) {
      error = String(e);
    }
    refreshStatus(0);
  }

  onMount(() => {
    void attempt(async () => {
      await load();
      auto = (await api.cloudStatus()).auto;
    });
  });

  const choose = (destination: api.Destination | null) =>
    attempt(async () => {
      await api.cloudSetDestination(destination);
      await load();
    });

  async function chooseFolder() {
    const picked = await pickFolder({ title: "Choose a folder for cloud backups", directory: true });
    if (typeof picked === "string") await choose({ kind: "folder", path: picked });
    // The radio buttons show what is saved, also after a cancelled picker.
    else await attempt(load);
  }

  const include = (choice: keyof api.Choices, on: boolean) =>
    attempt(async () => {
      if (!view) return;
      view.include = { ...view.include, [choice]: on };
      await api.cloudSetInclude(view.include);
    });

  const setAuto = (on: boolean) =>
    attempt(async () => {
      auto = on;
      await api.cloudSetAuto(on);
    });
</script>

{#if error}<p class="banner error">{error}</p>{/if}
{#if view}
  <section>
    <label class="option first">
      <input type="radio" name="cloud" checked={!view.destination} onchange={() => choose(null)} />
      <span><b>No cloud backup</b></span>
    </label>
    <label class="option">
      <input type="radio" name="cloud" checked={view.destination?.kind === "folder"} onchange={chooseFolder} />
      <span>
        <b>A folder</b>
        <span class="desc">
          {#if view.destination?.kind === "folder"}
            {view.destination.path}
          {:else}
            One that Dropbox, Google Drive, OneDrive or iCloud Drive keeps in step, or on a network drive.
          {/if}
        </span>
      </span>
    </label>
    <label class="option">
      <input type="radio" name="cloud" checked={!!remote} disabled={!services} onchange={() => chooseService(firstService)} />
      <span>
        <b>A cloud service or server (no app needed)</b>
        <span class="desc">
          Dropbox, OneDrive, Google Drive, pCloud, Box, or your own WebDAV, SFTP or S3 server. With an optional module.
        </span>
      </span>
    </label>
    {#if remote && services}
      <ServicePicker info={services} chosen={remote} forms={false} onchoose={chooseService} onchanged={() => attempt(load)} />
    {/if}
  </section>
  {#if view.destination}
    <section>
      <b>What to back up</b>
      {#each order as kind (kind)}
        {@const { choice, name } = kinds[kind]}
        <label class="option">
          <input type="checkbox" checked={view.include[choice]} onchange={(e) => include(choice, e.currentTarget.checked)} />
          <span>{name}</span>
        </label>
      {/each}
      <label class="option">
        <input type="checkbox" checked={auto} onchange={(e) => setAuto(e.currentTarget.checked)} />
        <span>
          <b>Back up automatically</b>
          <span class="desc">
            Your libraries go up a few minutes after something changed. Music can be many gigabytes, so it only joins after you
            press Back up now in Settings → Cloud, once your libraries are imported.
          </span>
        </span>
      </label>
    </section>
  {/if}
{/if}
