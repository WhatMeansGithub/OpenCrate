<script lang="ts">
  // "What's new" pop-up: the changes in a version, from the update server
  // (before updating) or the bundled changelog (after).
  import { render } from "./changelog";
  import { openDownloads, openRelease } from "$lib/api";

  interface Props {
    version: string;
    notes: string;
    /** Heading, e.g. "What's new in OpenCrate 0.1.4". */
    title?: string;
    onclose: () => void;
  }
  let { version, notes, title, onclose }: Props = $props();
  const html = $derived(render(notes));

  // Links can't open inside the app: send release-page links to the
  // browser; anything else is ignored.
  function click(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    if (a.href.startsWith("https://github.com/WhatMeansGithub/OpenCrate-releases")) openDownloads();
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={onclose}>
  <div class="dialog" role="dialog" tabindex="-1" aria-modal="true" aria-label={title ?? `What's new in OpenCrate ${version}`} onclick={(e) => e.stopPropagation()}>
    <header>
      <h3>{title ?? `What's new in OpenCrate ${version}`}</h3>
      <button class="close" onclick={onclose} aria-label="Close">×</button>
    </header>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="body" onclick={click}>
      {#if notes.trim()}
        <!-- eslint-disable-next-line svelte/no-at-html-tags -- escaped by render() -->
        {@html html}
      {:else}
        <p class="muted">No notes for this version.</p>
      {/if}
    </div>
    <footer>
      <button class="link" onclick={() => openRelease(version)} title="Opens the release page in your browser">
        View this release on GitHub ↗
      </button>
      <button class="primary" onclick={onclose}>OK</button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.5);
    padding: 24px;
  }
  .dialog {
    width: min(560px, 100%);
    max-height: min(640px, 100%);
    display: flex;
    flex-direction: column;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 10px;
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 18px 8px;
  }
  h3 {
    margin: 0;
    font-size: 16px;
  }
  .close {
    border: none;
    background: none;
    color: var(--muted);
    font-size: 20px;
    cursor: pointer;
  }
  .body {
    overflow-y: auto;
    padding: 0 18px 8px;
    font-size: 13px;
    line-height: 1.5;
  }
  .body :global(h4) {
    margin: 14px 0 4px;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
  }
  .body :global(ul) {
    margin: 0;
    padding-left: 18px;
  }
  .body :global(li) {
    margin: 3px 0;
  }
  .body :global(a) {
    color: var(--accent);
  }
  .body :global(code) {
    font-size: 12px;
  }
  .muted {
    color: var(--muted);
  }
  .link {
    border: none;
    background: none;
    padding: 0;
    font: inherit;
    font-size: 13px;
    color: var(--accent);
    cursor: pointer;
  }
  .link:hover {
    text-decoration: underline;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 18px 14px;
  }
  .primary {
    font: inherit;
    padding: 6px 18px;
    border: none;
    border-radius: 6px;
    background: var(--accent);
    color: var(--accent-text);
    cursor: pointer;
  }
</style>
