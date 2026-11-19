<script lang="ts">
  // Settings → Appearance → App icon: every icon to choose from.
  import { appIcons } from "$lib/appIcons";

  interface Props {
    current: string;
    onpick: (id: string) => void;
    onclose: () => void;
  }
  let { current, onpick, onclose }: Props = $props();
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onclose()} />

<div class="backdrop" role="presentation" onclick={onclose}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Choose the app icon" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()}>
    <header>
      <h2>App icon</h2>
      <button class="secondary compact" onclick={onclose}>Close</button>
    </header>
    <p class="muted small">
      Shown in the Dock (macOS) or on the taskbar (Windows) while OpenCrate is open. The icon in Finder or
      Explorer stays the standard one.
    </p>
    <div class="grid">
      {#each appIcons as icon (icon.id)}
        <button class="choice" class:on={current === icon.id} aria-pressed={current === icon.id} onclick={() => onpick(icon.id)}>
          <img src="/app-icons/{icon.id}.png" alt="" width="84" height="84" loading="lazy" />
          <span>{icon.name}</span>
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.5);
  }
  .dialog {
    width: min(640px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    padding: 16px 20px 20px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  h2 {
    margin: 0;
    font-size: 16px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
    gap: 8px;
    margin-top: 12px;
  }
  .choice {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 6px;
    border: 2px solid transparent;
    border-radius: 10px;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .choice:hover {
    background: var(--hover, rgba(128, 128, 128, 0.15));
  }
  .choice.on {
    border-color: var(--accent);
  }
  .muted {
    color: var(--muted, inherit);
  }
</style>
