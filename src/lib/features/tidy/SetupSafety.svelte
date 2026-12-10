<script lang="ts">
  // Setup step: what to keep before a file's tags change.
  import type { SetupStepProps } from "$lib/features/types";

  let { settings, save }: SetupStepProps = $props();
</script>

<section>
  <label class="option first">
    <input type="radio" name="backup" checked={settings.file_backup_mode === "tags"} onchange={() => save({ ...settings, file_backup_mode: "tags" })} />
    <span>
      <b>Tags and artwork (recommended)</b>
      <span class="desc">Before OpenCrate changes a file, it keeps a copy of its tags and cover. Small, and enough to undo any change.</span>
    </span>
  </label>
  <label class="option">
    <input type="radio" name="backup" checked={settings.file_backup_mode === "full"} onchange={() => save({ ...settings, file_backup_mode: "full" })} />
    <span>
      <b>The whole file</b>
      <span class="desc">Keeps a full copy of each file before changing it. Safest, but uses a lot of disk space.</span>
    </span>
  </label>
  <p class="desc">OpenCrate never re-encodes your audio when it changes tags, and DJ app libraries are always backed up before any write.</p>
</section>
