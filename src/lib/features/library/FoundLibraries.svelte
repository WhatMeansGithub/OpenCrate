<script lang="ts">
  // "Found DJ libraries not in OpenCrate yet": shown after startup. Add them,
  // or not now (asked again next start), optionally never again for these.
  import { untrack } from "svelte";
  import { ignoreLibraries, type FoundLibrary } from "$lib/api";

  interface Props {
    libraries: FoundLibrary[];
    /** Import these (one after another). */
    onadd: (libs: FoundLibrary[]) => Promise<void>;
    /** The banner is done (added, or put off for this session). */
    onclose: () => void;
  }
  let { libraries, onadd, onclose }: Props = $props();

  // All ticked to start with (the list is fixed while the banner shows).
  let ticked: Set<string> = $state(untrack(() => new Set(libraries.map((l) => l.path))));
  let never = $state(false);
  let busy = $state(false);
  let error = $state("");

  function toggle(path: string, on: boolean) {
    const next = new Set(ticked);
    if (on) next.add(path);
    else next.delete(path);
    ticked = next;
  }

  async function add() {
    busy = true;
    error = "";
    try {
      const chosen = libraries.filter((l) => ticked.has(l.path));
      const rest = libraries.filter((l) => !ticked.has(l.path));
      if (never && rest.length) await ignoreLibraries(rest);
      await onadd(chosen);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  async function notNow() {
    try {
      if (never) await ignoreLibraries(libraries);
      onclose();
    } catch (e) {
      error = String(e);
    }
  }
  const one = $derived(libraries.length === 1);
</script>

<div class="found" role="status">
  <div class="text">
    {#if one}
      Found your <b>{libraries[0].name}</b> library on this computer. It isn't in OpenCrate yet.
      <span class="muted path" title={libraries[0].path}>{libraries[0].path}</span>
    {:else}
      Found {libraries.length} DJ libraries on this computer that aren't in OpenCrate yet:
      <span class="list">
        {#each libraries as l (l.path)}
          <label title={l.path}>
            <input type="checkbox" checked={ticked.has(l.path)} onchange={(e) => toggle(l.path, e.currentTarget.checked)} />
            {l.name}
          </label>
        {/each}
      </span>
    {/if}
    {#if error}<span class="error">{error}</span>{/if}
  </div>
  <div class="actions">
    <label class="never" title="OpenCrate won't offer {one ? 'this library' : 'the libraries you don’t add'} again. You can change this in Settings → General.">
      <input type="checkbox" bind:checked={never} />
      Don't ask again
    </label>
    <button class="primary" onclick={add} disabled={busy || ticked.size === 0}>
      {busy ? "Adding…" : one ? "Add it" : `Add ${ticked.size === libraries.length ? "them" : ticked.size}`}
    </button>
    <button class="link" onclick={notNow} disabled={busy}>Not now</button>
  </div>
</div>

<style>
  .found {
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
  .text {
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 360px;
    font-size: 12px;
  }
  .list {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 4px 12px;
  }
  .list label,
  .never {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    cursor: pointer;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }
  .never {
    color: var(--muted);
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
    cursor: default;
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
  .muted {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
</style>
