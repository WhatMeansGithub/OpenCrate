<script lang="ts">
  // Asks the person when a player wants to connect to the remote library.
  // Renders nothing.
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { ask } from "@tauri-apps/plugin-dialog";
  import type { AppContext } from "$lib/features/types";
  import { remoteAnswer } from "./api";

  // The app hands every panel the open tab and its context; not needed here.
  let { page: _page, ctx: _ctx }: { page: string; ctx: AppContext } = $props();

  interface Question {
    id: number;
    name: string;
    address: string;
  }

  onMount(() => {
    let unlisten: UnlistenFn | undefined;
    void listen<Question>("remote-trust-request", async (e) => {
      const { id, name, address } = e.payload;
      const allow = await ask(
        `"${name}" (${address}) wants to browse and play your OpenCrate library over the network.\n\nOnly allow players you know.`,
        { title: "Allow this player?", kind: "info", okLabel: "Allow", cancelLabel: "Don't allow" },
      ).catch(() => false);
      await remoteAnswer(id, allow).catch(() => {});
    }).then((u) => (unlisten = u));
    return () => unlisten?.();
  });
</script>
