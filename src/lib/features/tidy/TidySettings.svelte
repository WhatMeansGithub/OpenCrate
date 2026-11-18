<script lang="ts">
  // Settings → Tidy & backups: where Tidy writes, and how files are backed up.
  import type { SettingsPageProps } from "$lib/features/types";

  let { settings, save }: SettingsPageProps = $props();
</script>

<h3>Where Tidy writes its changes</h3>
<section>
  <p class="desc first">Audio files are always changed (each backed up first). Also update:</p>
  <label class="option">
    <input type="checkbox" checked={settings.write_rekordbox_db} onchange={(e) => save({ ...settings, write_rekordbox_db: e.currentTarget.checked })} />
    <span>
      <b>Write Tidy's changes into Rekordbox's library</b>
      <span class="desc">
        Changes appear in Rekordbox straight away, without “Reload Tag”. OpenCrate backs up Rekordbox's database first
        (restore it from Backups at any time), and Rekordbox must be closed while applying. Turn this off to only change
        the audio files and use Rekordbox's “Reload Tag” yourself.
      </span>
    </span>
  </label>
  <label class="option">
    <input type="checkbox" checked={settings.write_engine_db} onchange={(e) => save({ ...settings, write_engine_db: e.currentTarget.checked })} />
    <span>
      <b>Keep Engine DJ's library in step</b>
      <span class="desc">Engine DJ doesn't re-read tags by itself, so OpenCrate updates its library too (backed up first). Engine DJ must be closed while applying.</span>
    </span>
  </label>
</section>
<h3>Missing artwork</h3>
<section>
  <label class="option">
    <input type="checkbox" checked={settings.art_auto_apply} onchange={(e) => save({ ...settings, art_auto_apply: e.currentTarget.checked })} />
    <span>
      <b>Add artwork found online without asking</b>
      <span class="desc">
        Only when the artist and title match exactly; anything less certain still waits for you to confirm. Each file is
        backed up first and every change can be undone. Off by default.
      </span>
    </span>
  </label>
</section>
<h3>Before changing audio files, back up…</h3>
<section>
  <label class="option">
    <input type="radio" name="mode" checked={settings.file_backup_mode === "tags"} onchange={() => save({ ...settings, file_backup_mode: "tags" })} />
    <span>
      <b>Tags and artwork only</b> <span class="tag">recommended</span>
      <span class="desc">
        Saves everything in the file except the audio itself (a few KB to a few MB per file). Undo restores the exact
        original file, byte for byte. M4A files are always copied in full, since their tags and audio are intertwined.
      </span>
    </span>
  </label>
  <label class="option">
    <input type="radio" name="mode" checked={settings.file_backup_mode === "full"} onchange={() => save({ ...settings, file_backup_mode: "full" })} />
    <span>
      <b>The entire file</b>
      <span class="desc">A complete copy of every file before it's changed. Uses as much space as the files themselves (often 10–70 MB each).</span>
    </span>
  </label>
</section>
