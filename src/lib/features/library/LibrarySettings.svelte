<script lang="ts">
  // Settings → Library: options for how the library shows and syncs songs.
  import type { SettingsPageProps } from "$lib/features/types";

  let { settings, save }: SettingsPageProps = $props();

  const cueTypes: [string, string, string][] = [
    ["both", "Hot and memory cues", "Show and sync every cue."],
    ["hot", "Hot cues only", "Memory cues are neither shown nor copied. Memory cues already in a library are left alone."],
    ["memory", "Memory cues only", "Hot cues are neither shown nor copied. Hot cues already in a library are left alone."],
  ];
</script>

<h3>Cues</h3>
<section>
  <p class="desc first">
    Which cues the library shows and which a sync copies. Engine DJ has no memory cues, so they go into free hot cue
    slots there. The setting never deletes or overwrites anything in a library.
  </p>
  {#each cueTypes as [value, title, desc] (value)}
    <label class="option">
      <input type="radio" name="cue-types" checked={settings.cue_types === value} onchange={() => save({ ...settings, cue_types: value })} />
      <span><b>{title}</b><span class="desc">{desc}</span></span>
    </label>
  {/each}
</section>
