<script lang="ts">
  // "No app needed": which service, and connecting it. Used by Settings →
  // Cloud and by the setup step.
  import { ask } from "$lib/dialog.svelte";
  import NeedsModule from "$lib/modules/NeedsModule.svelte";
  import { isCancelled, track } from "$lib/status.svelte";
  import * as api from "./api";
  import ServerForm from "./ServerForm.svelte";
  import { cloud } from "./state.svelte";

  interface Props {
    info: api.Services;
    /** The service the backups go to. */
    chosen: api.Service;
    /** Show the forms for your own server (the setup step doesn't). */
    forms: boolean;
    onchoose: (service: api.Service) => void;
    /** Something was connected, disconnected or installed. */
    onchanged: () => Promise<unknown>;
  }
  let { info, chosen, forms, onchoose, onchanged }: Props = $props();

  const service = $derived(info.services.find((s) => s.id === chosen));
  const form = $derived(chosen === "webdav" || chosen === "sftp" || chosen === "s3" ? chosen : null);

  let error = $state("");
  /** What the last connection said, and about which service. */
  let message = $state<{ service: api.Service; text: string } | null>(null);

  /** Run a connection task: one cloud task at a time, shown in the status bar. */
  async function run(work: () => Promise<void>) {
    if (cloud.busy) return;
    cloud.busy = "connect";
    cloud.note = "";
    error = "";
    message = null;
    try {
      await work();
      await onchanged();
    } catch (e) {
      if (!isCancelled(e) && String(e) !== "stopped") error = String(e);
    } finally {
      cloud.busy = "";
    }
  }

  const stop = () => void api.cloudStop("connect");

  const signIn = (s: api.ServiceInfo) =>
    run(async () => {
      await track(`Waiting for you to sign in to ${s.name} in the browser…`, api.cloudConnect(s.id), stop);
      message = { service: s.id, text: `${s.name} is connected.` };
    });

  const connectServer = (s: api.ServiceInfo, login: api.Login) =>
    run(async () => {
      const key = await track(`Connecting to your ${s.name}…`, api.cloudConnectServer(login), stop);
      const text = key
        ? `Connected. The server's key is ${key}: if you can, check that it matches the one the server shows.`
        : "Connected.";
      message = { service: s.id, text };
    });

  async function disconnect(s: api.ServiceInfo) {
    const forgets = s.id === "sftp" ? "sign-in and the server's saved key" : "sign-in";
    const ok = await ask(`OpenCrate forgets its ${s.name} ${forgets}. The backups already there stay.`, {
      title: `Disconnect ${s.name}?`,
      okLabel: "Disconnect",
    });
    if (ok) await run(() => api.cloudDisconnect(s.id));
  }

  function pick(id: string) {
    error = "";
    onchoose(id as api.Service);
  }
</script>

<div class="picker">
  <div class="update-row">
    <label for="cloud-service">Service</label>
    <select id="cloud-service" value={chosen} disabled={!!cloud.busy} onchange={(e) => pick(e.currentTarget.value)}>
      {#each info.services as s (s.id)}
        <option value={s.id}>{s.name}{s.connected ? " (connected)" : ""}</option>
      {/each}
    </select>
  </div>
  {#if service?.unavailable && !service.connected}
    <p class="desc">{service.unavailable}</p>
  {:else if !info.installed}
    <NeedsModule id="rclone" purpose={`Backing up to ${service?.name} without its app`} onready={() => onchanged()} />
  {:else if service?.connected}
    <div class="update-row">
      <span class="muted small">{message?.service === chosen ? message.text : `${service.name} is connected.`}</span>
      <button class="secondary" onclick={() => disconnect(service)} disabled={!!cloud.busy}>Disconnect</button>
    </div>
  {:else if service && form}
    {#if forms}
      {#key form}
        <ServerForm service={form} busy={!!cloud.busy} onconnect={(login) => connectServer(service, login)} />
      {/key}
    {:else}
      <p class="desc">After setup, fill in your server's details in Settings → Cloud.</p>
    {/if}
  {:else if service}
    <div class="update-row">
      <button class="secondary" onclick={() => signIn(service)} disabled={!!cloud.busy}>Connect {service.name}…</button>
    </div>
  {/if}
  {#if error}<p class="banner error">{error}</p>{/if}
</div>

<style>
  .picker {
    padding-left: 28px;
  }
</style>
