<script lang="ts">
  // First-run setup: a short walk through the choices most people want to
  // make once. The steps come from the features (`setupSteps` in feature.ts)
  // plus one built-in Look step; each step saves its choices as they are
  // made, so Skip or closing never loses anything and the picks are simply
  // the defaults, changeable later in Settings.
  import { getSettings, setSettings, setupFinish, type Settings } from "$lib/api";
  import { activeFeatures } from "$lib/features/state.svelte";
  import type { SetupStep } from "$lib/features/types";
  import SetupTheme from "./SetupTheme.svelte";
  import SetupLook from "./SetupLook.svelte";
  import SetupUpdates from "./SetupUpdates.svelte";

  interface Props {
    /** A fresh install (not "Run setup again"): steps may apply their recommended picks. */
    fresh: boolean;
    onclose: () => void;
  }
  let { fresh, onclose }: Props = $props();

  const THEME: SetupStep = {
    id: "theme",
    title: "Theme",
    blurb: "Light, dark, or the same as your computer.",
    order: 45,
    component: SetupTheme,
  };
  const LOOK: SetupStep = {
    id: "look",
    title: "Track list size",
    blurb: "How big the text and rows are.",
    order: 50,
    component: SetupLook,
  };
  const UPDATES: SetupStep = {
    id: "updates",
    title: "Updates",
    blurb: "How new versions of OpenCrate arrive.",
    order: 55,
    component: SetupUpdates,
  };
  const steps = $derived(
    [...activeFeatures().flatMap((f) => f.setupSteps ?? []), THEME, LOOK, UPDATES].sort((a, b) => a.order - b.order),
  );

  let settings = $state<Settings | null>(null);
  let index = $state(0);
  let error = $state("");
  getSettings()
    .then((s) => (settings = s))
    .catch((e) => (error = String(e)));

  // Steps save through here so each one starts from the latest settings.
  async function save(next: Settings) {
    try {
      await setSettings(next);
      settings = next;
    } catch (e) {
      error = String(e);
    }
  }

  const last = $derived(index === steps.length - 1);
  const step = $derived(steps[index]);

  async function finish() {
    try {
      await setupFinish();
    } catch {
      // Not critical: the dialog would just be offered once more.
    }
    onclose();
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && finish()} />
<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Set up OpenCrate">
    <header>
      <div class="hint">Set up OpenCrate · step {index + 1} of {steps.length}</div>
      <h2>{step.title}</h2>
      <p class="muted">{step.blurb}</p>
    </header>
    <div class="body settings-content">
      {#if error}<p class="banner error">{error}</p>{/if}
      {#if settings}
        {#key step.id}
          <step.component {settings} {save} {fresh} />
        {/key}
      {/if}
    </div>
    <footer>
      <button class="link" onclick={finish}>Skip setup</button>
      <span class="spacer"></span>
      {#if index > 0}<button class="secondary" onclick={() => (index -= 1)}>Back</button>{/if}
      {#if last}
        <button class="primary" onclick={finish}>Done</button>
      {:else}
        <button class="primary" onclick={() => (index += 1)}>Next</button>
      {/if}
    </footer>
    {#if last}<p class="after muted">All of this can be changed later in Settings; Settings → General has "Run setup again".</p>{/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 200;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.55);
    padding: 24px;
  }
  .dialog {
    width: min(620px, 100%);
    max-height: min(680px, 100%);
    display: flex;
    flex-direction: column;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 4px;
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5);
  }
  header {
    padding: 16px 20px 6px;
    text-align: center;
  }
  .hint {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
  }
  h2 {
    margin: 4px 0 2px;
    font-size: 18px;
  }
  .muted {
    color: var(--muted);
    font-size: 14px;
    margin: 0;
  }
  .body {
    font-size: 15px;
    padding: 8px 20px 12px;
    overflow-y: auto;
    /* One fixed size for every step, so the dialog never grows or shrinks
       (the size step's preview changes height as the slider moves). */
    height: 400px;
    min-height: 0;
  }
  /* The explanations are what people read to choose: keep them comfortable. */
  .body :global(.desc) {
    font-size: 14px;
    line-height: 1.5;
  }
  /* Plain explanations sit in the middle; choices (radio / checkbox rows) keep
     their controls on the left so they stay easy to scan. */
  .body :global(section > p),
  .body :global(.sizer) {
    text-align: center;
    justify-content: center;
    margin-left: auto;
    margin-right: auto;
  }
  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 20px 14px;
    border-top: 1px solid var(--border);
  }
  .spacer {
    flex: 1;
  }
  .after {
    text-align: center;
    padding: 0 20px 12px;
  }
  .banner.error {
    background: var(--danger-bg);
    color: var(--danger);
    padding: 8px 12px;
    border-radius: 3px;
  }
</style>
