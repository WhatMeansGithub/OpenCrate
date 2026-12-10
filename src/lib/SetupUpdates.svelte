<script lang="ts">
  // Setup step: how updates arrive (the same setting as Settings → General).
  import type { SetupStepProps } from "$lib/features/types";
  import { updates } from "$lib/updates.svelte";
  import { updateModes } from "$lib/updateModes";
  import type { UpdateMode } from "$lib/api";

  let { settings, save }: SetupStepProps = $props();

  function choose(update_mode: UpdateMode) {
    updates.mode = update_mode;
    save({ ...settings, update_mode });
  }
</script>

<section>
  {#each updateModes as [mode, title, desc] (mode)}
    <label class="option">
      <input type="radio" name="setup-updates" checked={settings.update_mode === mode} onchange={() => choose(mode)} />
      <span><b>{title}</b><span class="desc">{desc}</span></span>
    </label>
  {/each}
</section>
