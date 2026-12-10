<script lang="ts">
  // A DJ app dropdown plus the library location for it: the default one if
  // found, or one the user locates by hand (validated by the backend and
  // remembered on this computer).
  import { open } from "@tauri-apps/plugin-dialog";
  import { locateLibrary, type AppId, type AppInfo } from "$lib/api";

  interface Props {
    label: string;
    apps: AppInfo[];
    /** Why an app can't be chosen here, or null if it can. */
    unavailable: (app: AppInfo) => string | null;
    app: AppId | null;
    /** The resolved library path, or null if none. */
    path: string | null;
  }
  let { label, apps, unavailable, app = $bindable(), path = $bindable() }: Props = $props();

  const info = $derived(apps.find((a) => a.id === app) ?? null);
  let manual: string | null = $state(null);
  let error = $state("");

  const storageKey = (id: AppId) => `krate.library.${id}`;
  function remembered(id: AppId): string | null {
    try {
      return localStorage.getItem(storageKey(id));
    } catch {
      return null;
    }
  }
  function remember(id: AppId, value: string | null) {
    try {
      if (value) localStorage.setItem(storageKey(id), value);
      else localStorage.removeItem(storageKey(id));
    } catch {
      // Not remembering is fine.
    }
  }

  // When the app changes, load its remembered location (if any).
  $effect(() => {
    manual = app ? remembered(app) : null;
    error = "";
  });

  // The location in use: a hand-picked one wins over the detected default.
  $effect(() => {
    path = manual ?? info?.detected ?? null;
  });

  async function locate() {
    if (!info) return;
    const picked = await open({
      title: `Locate ${info.name} library`,
      directory: info.pick.kind === "folder",
      defaultPath: info.browse_from ?? undefined,
      filters:
        info.pick.kind === "file" ? [{ name: info.name, extensions: info.pick.extensions }] : undefined,
    });
    if (typeof picked !== "string") return;
    error = "";
    try {
      manual = await locateLibrary(info.id, picked);
      remember(info.id, manual);
    } catch (e) {
      error = String(e);
    }
  }

  function useDefault() {
    if (!info) return;
    manual = null;
    remember(info.id, null);
  }
</script>

<div class="picker">
  <label class="row">
    <span class="label">{label}</span>
    <select bind:value={app}>
      {#each apps as a (a.id)}
        {@const why = unavailable(a)}
        <option value={a.id} disabled={why !== null}>{a.name}{why ? ` (${why})` : ""}</option>
      {/each}
    </select>
  </label>

  {#if info}
    <div class="location">
      {#if path}
        <div class="found" title={path}>
          <span class="ok">✓</span>
          <span class="path">{path}</span>
        </div>
        <div class="links">
          {#if info.id !== "opencrate"}<button type="button" class="link" onclick={locate}>Change…</button>{/if}
          {#if manual && info.detected}
            <button type="button" class="link" onclick={useDefault}>Use default location</button>
          {/if}
        </div>
      {:else}
        <p class="missing">
          {info.pick.kind === "file" && info.id === "rekordbox_xml"
            ? "Choose an export file."
            : `No ${info.name} library found in its default location.`}
        </p>
        <p class="hint">{info.locate_hint}</p>
        <button type="button" class="locate" onclick={locate}>Locate…</button>
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
    </div>
  {/if}
</div>

<style>
  .picker {
    margin-bottom: 14px;
  }
  .row {
    display: grid;
    grid-template-columns: 56px minmax(0, 1fr);
    align-items: center;
    gap: 10px;
  }
  .label {
    color: var(--muted);
  }
  select {
    width: 100%;
    min-width: 0;
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 6px 8px;
    font: inherit;
  }
  .location {
    margin: 6px 0 0 66px;
    font-size: 12px;
    min-width: 0;
  }
  .found {
    display: flex;
    gap: 6px;
    min-width: 0;
  }
  .ok {
    color: var(--ok);
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--muted);
    direction: rtl;
    text-align: left;
  }
  .links {
    margin-top: 2px;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    margin-right: 12px;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
  }
  .missing {
    margin: 0 0 4px;
    color: var(--warn);
  }
  .hint {
    margin: 0 0 6px;
    color: var(--muted);
  }
  .locate {
    background: none;
    border: 1px solid var(--border);
    color: var(--text);
    border-radius: 3px;
    padding: 4px 10px;
    font: inherit;
    cursor: pointer;
  }
  .error {
    color: var(--danger);
    margin: 4px 0 0;
  }
</style>
