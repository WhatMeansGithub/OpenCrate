<script lang="ts">
  // The form for a server of your own (WebDAV, SFTP, S3). The fields are only
  // kept while the form is open; OpenCrate tries them before saving anything.
  import { open as pickFile } from "@tauri-apps/plugin-dialog";
  import type { Login } from "./api";

  interface Props {
    service: "webdav" | "sftp" | "s3";
    busy: boolean;
    onconnect: (login: Login) => void;
  }
  let { service, busy, onconnect }: Props = $props();

  let url = $state("");
  let user = $state("");
  let password = $state("");
  let allowPlain = $state(false);
  let host = $state("");
  let port = $state(22);
  let keyFile = $state("");
  let keyPassphrase = $state("");
  let folder = $state("");
  let endpoint = $state("");
  let region = $state("");
  let bucket = $state("");
  let accessKey = $state("");
  let secretKey = $state("");

  const filled = $derived(
    service === "webdav"
      ? !!url.trim()
      : service === "sftp"
        ? !!host.trim() && !!user.trim() && !!(password || keyFile)
        : !!bucket.trim() && !!accessKey.trim() && !!secretKey.trim(),
  );

  async function chooseKey() {
    const picked = await pickFile({ title: "Choose your private key file" });
    if (typeof picked === "string") keyFile = picked;
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !filled) return;
    if (service === "webdav") onconnect({ service, url, user, password, allow_plain: allowPlain });
    else if (service === "sftp")
      onconnect({ service, host, port: port || 22, user, password, key_file: keyFile, key_passphrase: keyPassphrase, folder });
    else
      onconnect({
        service,
        endpoint,
        region,
        bucket,
        access_key: accessKey,
        secret_key: secretKey,
        allow_plain: allowPlain,
      });
  }
</script>

<form onsubmit={submit} autocomplete="off">
  {#if service === "webdav"}
    <label>Address <input bind:value={url} placeholder="https://nas.example.com/dav" spellcheck="false" autocapitalize="off" /></label>
    <label>User name <input bind:value={user} spellcheck="false" autocapitalize="off" /></label>
    <label>Password <input type="password" bind:value={password} /></label>
    <p class="desc">Nextcloud: the WebDAV address from its Files settings. Use an app password if you can.</p>
  {:else if service === "sftp"}
    <label>Server <input bind:value={host} placeholder="nas.local" spellcheck="false" autocapitalize="off" /></label>
    <label>Port <input type="number" min="1" max="65535" bind:value={port} /></label>
    <label>User name <input bind:value={user} spellcheck="false" autocapitalize="off" /></label>
    <label>Password <input type="password" bind:value={password} disabled={!!keyFile} /></label>
    <div class="row">
      <span>Or a key file</span>
      <span class="muted small path">{keyFile || "none"}</span>
      <button type="button" class="secondary compact" onclick={chooseKey}>Choose…</button>
      {#if keyFile}<button type="button" class="link" onclick={() => (keyFile = "")}>Use the password</button>{/if}
    </div>
    {#if keyFile}<label>Key passphrase <input type="password" bind:value={keyPassphrase} /></label>{/if}
    <label>Folder on the server <input bind:value={folder} placeholder="your home folder" spellcheck="false" autocapitalize="off" /></label>
    <p class="desc">
      OpenCrate saves the server's key the first time it connects and refuses the server if the key ever changes.
    </p>
  {:else}
    <label>Endpoint <input bind:value={endpoint} placeholder="empty for Amazon S3" spellcheck="false" autocapitalize="off" /></label>
    <label>Region <input bind:value={region} placeholder="e.g. eu-central-1" spellcheck="false" autocapitalize="off" /></label>
    <label>Bucket <input bind:value={bucket} spellcheck="false" autocapitalize="off" /></label>
    <label>Access key <input bind:value={accessKey} spellcheck="false" autocapitalize="off" /></label>
    <label>Secret key <input type="password" bind:value={secretKey} /></label>
    <p class="desc">The bucket must exist already.</p>
  {/if}
  {#if service !== "sftp"}
    <label class="row">
      <input type="checkbox" bind:checked={allowPlain} />
      <span>Allow http, without encryption. Anyone on the network can then read your files and sign-in.</span>
    </label>
  {/if}
  <div class="row">
    <button class="secondary" disabled={busy || !filled}>Connect</button>
  </div>
</form>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 480px;
  }
  label:not(.row) {
    display: grid;
    grid-template-columns: 140px 1fr;
    align-items: center;
    gap: 8px;
  }
  input:not([type="checkbox"]) {
    min-width: 0;
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
</style>
