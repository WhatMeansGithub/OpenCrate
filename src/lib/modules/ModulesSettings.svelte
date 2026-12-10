<script lang="ts">
  import { track } from "$lib/status.svelte";
  // Settings → Modules: optional parts OpenCrate downloads only when wanted
  // (signed by OpenCrate, checked before installing), with Download / Update /
  // Remove.
  import { onDestroy, onMount } from "svelte";
  import { ask } from "$lib/dialog.svelte";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { megabytes, moduleInstall, moduleRemove, modulesList, onModuleProgress, type ModuleRow, type ModulesView } from "./api";

  let view = $state<ModulesView | null>(null);
  let error = $state("");
  let busy = $state<string | null>(null);
  let progress = $state<{ done: number; total: number } | null>(null);
  let unlisten: UnlistenFn | undefined;

  async function refresh() {
    try {
      view = await modulesList();
    } catch (e) {
      error = String(e);
    }
  }
  onMount(async () => {
    unlisten = await onModuleProgress((p) => {
      if (p.id === busy) progress = { done: p.done, total: p.total };
    });
    await refresh();
  });
  onDestroy(() => unlisten?.());

  async function install(m: ModuleRow) {
    busy = m.id;
    progress = null;
    error = "";
    try {
      await track("Downloading module…", moduleInstall(m.id));
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  async function remove(m: ModuleRow) {
    const ok = await ask(`Remove ${m.name}? You can download it again any time.`, {
      title: "Remove module?",
      kind: "warning",
      okLabel: "Remove",
    });
    if (!ok) return;
    busy = m.id;
    error = "";
    try {
      await moduleRemove(m.id);
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  const update = (m: ModuleRow) => !!m.installed && !!m.version && m.installed.version !== m.version;
</script>

<section>
  <p class="desc first">
    Some parts of OpenCrate are optional downloads, so the app stays small: audio analysis, file conversion and the like.
    OpenCrate offers them when you first need one. Every module is signed by OpenCrate and checked before it's installed.
  </p>
  {#if error}<p class="error">{error}</p>{/if}
  {#if !view}
    <p class="muted">Checking for modules…</p>
  {:else}
    {#if view.problem}
      <p class="muted">Couldn't load the list of modules: {view.problem}</p>
    {/if}
    {#if view.modules.length === 0 && !view.problem}
      <p class="muted">No modules are available yet. They'll appear here once there are some.</p>
    {/if}
    {#each view.modules as m (m.id)}
      <div class="module">
        <div class="info">
          <b>{m.name}</b>
          {#if m.installed}<span class="tag">Installed {m.installed.version}</span>{/if}
          {#if m.description}<p class="desc">{m.description}</p>{/if}
          {#if !m.compatible}
            <p class="desc warn">This version needs OpenCrate {m.min_app_version} or newer. Update OpenCrate first.</p>
          {:else if m.version && m.size === null}
            <p class="desc">Not available for this computer.</p>
          {/if}
          {#if busy === m.id && progress}
            <div class="bar"><div style:width="{(100 * progress.done) / Math.max(1, progress.total)}%"></div></div>
          {/if}
        </div>
        <div class="actions">
          {#if m.version && m.size !== null && m.compatible && (!m.installed || update(m))}
            <button class="reset" disabled={busy !== null} onclick={() => install(m)}>
              {busy === m.id ? "Downloading…" : `${update(m) ? "Update" : "Download"} (${megabytes(m.size)})`}
            </button>
          {/if}
          {#if m.installed}
            <button class="reset" disabled={busy !== null} onclick={() => remove(m)}>Remove</button>
          {/if}
        </div>
      </div>
    {/each}
  {/if}
</section>

<style>
  .module {
    display: flex;
    align-items: flex-start;
    gap: 16px;
    padding: 10px 0;
    border-top: 1px solid var(--border);
  }
  .info {
    flex: 1;
    min-width: 0;
  }
  .info .desc {
    margin: 4px 0 0;
  }
  .actions {
    display: flex;
    gap: 8px;
    flex: none;
  }
  .tag {
    margin-left: 8px;
    font-size: 11px;
    color: var(--ok);
  }
  .warn {
    color: var(--danger);
  }
  .error {
    color: var(--danger);
  }
  .muted {
    color: var(--muted);
  }
  .bar {
    margin-top: 6px;
    height: 4px;
    border-radius: 2px;
    background: var(--border);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
  }
</style>
