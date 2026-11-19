<script lang="ts">
  // Settings → Tidy & backups: where Tidy writes, and how files are backed up.
  import type { SettingsPageProps } from "$lib/features/types";

  import { artTestDiscogsToken } from "./api";

  let { settings, save }: SettingsPageProps = $props();

  const SOURCES: { key: string; label: string }[] = [
    { key: "local", label: "This computer (album folder, other tracks of the album, Rekordbox and Engine DJ's own covers)" },
    { key: "itunes", label: "iTunes" },
    { key: "deezer", label: "Deezer" },
    { key: "discogs", label: "Discogs (needs your own token, below)" },
    { key: "musicbrainz", label: "MusicBrainz / Cover Art Archive" },
  ];
  const isOff = (k: string) => (settings.art_sources_off ?? []).includes(k);
  const hasToken = $derived(settings.discogs_token.trim() !== "");
  function toggleSource(k: string, on: boolean) {
    const rest = (settings.art_sources_off ?? []).filter((x) => x !== k);
    save({ ...settings, art_sources_off: on ? rest : [...rest, k] });
  }

  let draft = $state("");
  $effect(() => { draft = settings.discogs_token; });
  let showToken = $state(false);
  let testing = $state(false);
  let testNote = $state("");
  let testOk = $state(false);
  function saveToken() {
    const t = draft.trim();
    if (t !== settings.discogs_token) save({ ...settings, discogs_token: t });
  }
  async function testToken() {
    testing = true;
    testNote = "";
    try {
      testNote = `Connected as ${await artTestDiscogsToken(draft.trim())}`;
      testOk = true;
    } catch (e) {
      testNote = String(e);
      testOk = false;
    } finally {
      testing = false;
    }
  }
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
  <h4>Where to look</h4>
  {#each SOURCES as src (src.key)}
    {@const unavailable = src.key === "discogs" && !hasToken}
    <label class="option">
      <input type="checkbox" checked={!isOff(src.key) && !unavailable} disabled={unavailable} onchange={(e) => toggleSource(src.key, e.currentTarget.checked)} />
      <span>
        <b>{src.label}</b>{#if unavailable} <span class="desc">add a token first</span>{/if}
      </span>
    </label>
  {/each}
  <h4>Discogs token</h4>
  <div class="token">
    <div class="token-row">
      <input
        type={showToken ? "text" : "password"}
        bind:value={draft}
        onblur={saveToken}
        onkeydown={(e) => { if (e.key === "Enter") saveToken(); }}
        autocomplete="off"
        spellcheck="false"
        aria-label="Discogs token"
      />
      <button type="button" class="secondary compact" onclick={() => (showToken = !showToken)}>{showToken ? "Hide" : "Show"}</button>
      <button type="button" class="secondary compact" onclick={testToken} disabled={testing || draft.trim() === ""}>{testing ? "Testing…" : "Test token"}</button>
      {#if testNote}<span class="test-note" role="status">{testNote}</span>{/if}
    </div>
    <p class="desc">
      Create a free token at discogs.com → Settings → Developers → Generate new token. OpenCrate only sends it to
      Discogs. Discogs is useful for vinyl and underground releases.
    </p>
  </div>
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

<style>
  .token {
    padding: 4px 0 8px;
  }
  .token-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .token-row input {
    width: min(100%, 360px);
  }
  .token .desc {
    margin: 6px 0 0;
    max-width: 70ch;
  }
  .test-note {
    font-size: 13px;
  }
</style>
