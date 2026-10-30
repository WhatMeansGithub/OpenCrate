<script lang="ts">
  // Settings → Remote library: let Denon / Engine OS players (SC6000, Prime)
  // on the network browse and play OpenCrate's library.
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import type { SettingsPageProps } from "$lib/features/types";
  import { remoteSetEnabled, remoteStatus, type RemoteStatus } from "./api";

  let {}: SettingsPageProps = $props();
  let status = $state<RemoteStatus | null>(null);
  let error = $state("");

  onMount(() => {
    let unlisten: UnlistenFn | undefined;
    const load = () => remoteStatus().then((s) => (status = s)).catch((e) => (error = String(e)));
    void load();
    void listen("remote-changed", load).then((u) => (unlisten = u));
    // Starting and stopping follow Engine DJ, a few seconds apart.
    const timer = setInterval(load, 4000);
    return () => {
      unlisten?.();
      clearInterval(timer);
    };
  });

  async function toggle(on: boolean) {
    error = "";
    try {
      status = await remoteSetEnabled(on);
    } catch (e) {
      error = String(e);
    }
  }
</script>

<h3>Remote library</h3>
<section>
  <p class="desc first">
    Lets Denon / Engine OS players (SC6000, Prime) on the same network browse and play the songs in OpenCrate's own library, like
    Engine DJ's Engine Remote Library, without a USB stick. This is a first version: playlists, track lists, search, artwork,
    playing and the cues of a track. Changes made in OpenCrate don't reach a connected player yet, and cues you make on the player
    aren't saved yet.
  </p>
  {#if error}<p class="banner error">{error}</p>{/if}
  {#if status}
    <label class="option">
      <input type="checkbox" checked={status.enabled} onchange={(e) => toggle(e.currentTarget.checked)} />
      <span>
        <b>Share OpenCrate's library with players on this network</b>
        <span class="desc">
          A player asks before it connects, and you decide. Only songs in OpenCrate's own library are shared, only with players you
          allow. Engine DJ uses the same network ports, so OpenCrate shares only while Engine DJ is closed.
        </span>
      </span>
    </label>
    {#if status.enabled}
      <p class="desc">
        {#if status.running}
          Sharing now. On the player, open the computer's library (Engine Remote Library) and confirm here.
        {:else if status.problem}
          {status.problem}
        {:else}
          Starting…
        {/if}
      </p>
    {/if}
  {:else if !error}
    <p class="muted">Loading…</p>
  {/if}
</section>
