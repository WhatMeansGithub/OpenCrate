<script lang="ts">
  import { track } from "$lib/status.svelte";
  // Shown by a feature that needs a module that isn't installed yet:
  // "<name> needs the <module> (N MB)" with a Download button. Calls
  // `onready` once it's installed (or straight away if it already is).
  import { onDestroy, onMount } from "svelte";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { megabytes, moduleInstall, moduleInstalled, modulesList, onModuleProgress, type ModuleRow } from "./api";

  interface Props {
    /** The module's id in the catalogue. */
    id: string;
    /** What needs it, e.g. "Analysing tracks". */
    purpose: string;
    onready: () => void;
  }
  let { id, purpose, onready }: Props = $props();

  let row = $state<ModuleRow | null>(null);
  let problem = $state("");
  let busy = $state(false);
  let progress = $state(0);
  let unlisten: UnlistenFn | undefined;

  onMount(async () => {
    try {
      if (await moduleInstalled(id)) return onready();
      const view = await modulesList();
      row = view.modules.find((m) => m.id === id) ?? null;
      if (!row) problem = view.problem ?? "This module isn't available yet.";
    } catch (e) {
      problem = String(e);
    }
    unlisten = await onModuleProgress((p) => {
      if (p.id === id) progress = p.done / Math.max(1, p.total);
    });
  });
  onDestroy(() => unlisten?.());

  async function download() {
    busy = true;
    problem = "";
    try {
      await track("Downloading module…", moduleInstall(id));
      onready();
    } catch (e) {
      problem = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="needs">
  {#if row}
    <p>
      {purpose} needs the <b>{row.name}</b> module{#if row.size !== null}&nbsp;({megabytes(row.size)}){/if}. It's downloaded once
      and can be removed in Settings → Modules.
    </p>
    {#if !row.compatible}
      <p class="warn">It needs OpenCrate {row.min_app_version} or newer. Update OpenCrate first.</p>
    {:else if row.size === null}
      <p class="warn">It isn't available for this computer.</p>
    {:else}
      <button class="primary" disabled={busy} onclick={download}>
        {busy ? `Downloading… ${Math.round(progress * 100)}%` : `Download module (${megabytes(row.size)})`}
      </button>
    {/if}
  {/if}
  {#if problem}<p class="warn">{problem}</p>{/if}
</div>

<style>
  .needs {
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--panel);
  }
  .needs p {
    margin: 0 0 8px;
  }
  .warn {
    color: var(--danger);
  }
</style>
