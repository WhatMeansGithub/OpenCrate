<script lang="ts">
  // Setup step: whose cues and beatgrid a song uses (Settings → General →
  // "Cues, grids and track info").
  import type { VersionPrefer } from "$lib/api";
  import type { SetupStepProps } from "$lib/features/types";

  let { settings, save }: SetupStepProps = $props();
</script>

<section>
  <p class="desc">
    The same song can have different cues and beatgrids in Rekordbox and Engine DJ. OpenCrate keeps all of them; this is the one
    it uses. You can change it per song.
  </p>
  <div class="field">
    <b>Cues and loops</b>
    <select value={settings.versions_cues} onchange={(e) => save({ ...settings, versions_cues: e.currentTarget.value as VersionPrefer })}>
      <option value="rekordbox">Use Rekordbox's</option>
      <option value="engine">Use Engine DJ's</option>
      <option value="own">None: I make my own in OpenCrate</option>
    </select>
  </div>
  <div class="field">
    <b>Beatgrids</b>
    <select value={settings.versions_grid} onchange={(e) => save({ ...settings, versions_grid: e.currentTarget.value as VersionPrefer })}>
      <option value="rekordbox">Use Rekordbox's when there is one</option>
      <option value="engine">Use Engine DJ's when there is one</option>
      <option value="own">OpenCrate analyses the grid</option>
    </select>
  </div>
  <div class="field">
    <b>When a USB stick and this computer both have a song</b>
    <select value={settings.versions_place} onchange={(e) => save({ ...settings, versions_place: e.currentTarget.value as "stick" | "computer" })}>
      <option value="stick">Use the version from the stick</option>
      <option value="computer">Use the version on this computer</option>
    </select>
  </div>
</section>
