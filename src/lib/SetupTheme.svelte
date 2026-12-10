<script lang="ts">
  // Setup step: the colour theme (the same setting as Settings → Appearance).
  import type { SetupStepProps } from "$lib/features/types";
  import { applyTheme } from "$lib/theme";
  import type { Theme } from "$lib/api";
  import ThemePicker from "./ThemePicker.svelte";

  let { settings, save }: SetupStepProps = $props();

  function choose(theme: Theme) {
    applyTheme(theme);
    save({ ...settings, theme });
  }
</script>

<section>
  <ThemePicker value={settings.theme} onchoose={choose} />
</section>
