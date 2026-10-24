<script lang="ts">
  // Banner offering a OpenCrate update (see updates.svelte.ts).
  import { activity } from "$lib/status.svelte";
  import { download, installAndRestart, skipThisVersion, updates } from "$lib/updates.svelte";
  import WhatsNew from "$lib/whatsnew/WhatsNew.svelte";

  let showNotes = $state(false);
</script>

{#if !updates.dismissed && ["available", "downloading", "ready", "installing"].includes(updates.state)}
  <div class="update">
    <div class="text">
      {#if updates.state === "available"}
        <strong>OpenCrate {updates.version} is available.</strong>
      {:else if updates.state === "downloading"}
        <strong>Downloading OpenCrate {updates.version}…</strong> {Math.round(updates.progress * 100)}%
      {:else if updates.state === "ready"}
        <strong>OpenCrate {updates.version} is ready to install.</strong>
        {#if updates.mode === "auto"}It will be installed when you quit OpenCrate.{/if}
        {#if activity.text}You can restart once OpenCrate has finished what it's doing.{/if}
      {:else}
        <strong>Installing OpenCrate {updates.version}…</strong>
      {/if}
      {#if updates.notes}
        <button class="link notes" onclick={() => (showNotes = true)}>See what's new</button>
      {/if}
    </div>
    <div class="actions">
      {#if updates.state === "available"}
        <button class="primary" onclick={download}>Download update</button>
        <button class="link" onclick={skipThisVersion}>Skip this version</button>
        <button class="link" onclick={() => (updates.dismissed = true)}>Later</button>
      {:else if updates.state === "ready"}
        <button class="primary" onclick={installAndRestart} disabled={!!activity.text}>Restart and update</button>
        <button class="link" onclick={() => (updates.dismissed = true)}>Later</button>
      {/if}
    </div>
  </div>
{/if}
{#if showNotes}
  <WhatsNew version={updates.version} notes={updates.notes} onclose={() => (showNotes = false)} />
{/if}

<style>
  .update {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    padding: 8px 16px;
    background: var(--accent-bg);
    border-bottom: 1px solid var(--border);
    font-size: 13px;
    flex: none;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-text);
    border: none;
    border-radius: 6px;
    padding: 5px 12px;
    font: inherit;
    cursor: pointer;
  }
  .primary:disabled {
    opacity: 0.5;
  }
  .notes {
    margin-left: 8px;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--text);
    text-decoration: underline;
    font: inherit;
    cursor: pointer;
  }
</style>
