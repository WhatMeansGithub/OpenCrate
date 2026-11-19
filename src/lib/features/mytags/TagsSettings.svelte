<script lang="ts">
  // Settings → Tags: your tags with how many songs have each; rename or delete.
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import type { SettingsPageProps } from "$lib/features/types";
  import { flash } from "$lib/status.svelte";
  import { mytagsDelete, mytagsList, mytagsRename, type TagInfo } from "./api";

  let {}: SettingsPageProps = $props();
  let tags = $state<TagInfo[]>([]);
  let loaded = $state(false);
  let renaming = $state<{ id: number; name: string } | null>(null);

  async function load() {
    try {
      tags = await mytagsList();
    } catch (e) {
      flash(`Couldn't read the tags: ${e}`, 10000);
    }
    loaded = true;
  }
  onMount(() => void load());

  const changed = () => window.dispatchEvent(new Event("krate:libraries-changed"));

  async function saveRename() {
    if (!renaming) return;
    const { id, name } = renaming;
    const next = name.trim();
    renaming = null;
    if (!next || tags.find((t) => t.id === id)?.name === next) return;
    try {
      await mytagsRename(id, next);
      changed();
    } catch (e) {
      flash(`Couldn't rename: ${e}`, 10000);
    }
    await load();
  }

  async function remove(tag: TagInfo) {
    const ok = await ask(`Delete the tag "${tag.name}"? It is taken off ${tag.count} ${tag.count === 1 ? "song" : "songs"}. The songs themselves stay.`, {
      title: "Delete tag?",
      kind: "warning",
      okLabel: "Delete",
    });
    if (!ok) return;
    try {
      await mytagsDelete(tag.id);
      changed();
    } catch (e) {
      flash(`Couldn't delete: ${e}`, 10000);
    }
    await load();
  }
</script>

<h3>Tags</h3>
<section>
  <p class="desc first">
    Your own tags on songs. Add them with right-click → Tags in the track list. Search the library for <code>#tagname</code> to
    find the songs that have one.
  </p>
  {#if loaded && tags.length === 0}
    <p class="desc">No tags yet.</p>
  {/if}
  <ul class="tags">
    {#each tags as tag (tag.id)}
      <li>
        {#if renaming?.id === tag.id}
          <!-- svelte-ignore a11y_autofocus -->
          <input
            autofocus
            bind:value={renaming.name}
            onkeydown={(e) => {
              if (e.key === "Enter") void saveRename();
              if (e.key === "Escape") renaming = null;
            }}
          />
          <button class="secondary compact" onclick={saveRename}>Save</button>
          <button class="secondary compact" onclick={() => (renaming = null)}>Cancel</button>
        {:else}
          <span class="name">{tag.name}</span>
          <span class="count">{tag.count.toLocaleString()} {tag.count === 1 ? "song" : "songs"}</span>
          <button class="secondary compact" onclick={() => (renaming = { id: tag.id, name: tag.name })}>Rename</button>
          <button class="danger compact" onclick={() => remove(tag)}>Delete</button>
        {/if}
      </li>
    {/each}
  </ul>
</section>

<style>
  .tags {
    list-style: none;
    margin: 8px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .name {
    min-width: 160px;
    font-weight: 600;
  }
  .count {
    color: var(--muted);
    font-size: 12px;
    min-width: 80px;
  }
  input {
    min-width: 160px;
  }
</style>
