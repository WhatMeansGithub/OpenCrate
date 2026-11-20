<script lang="ts">
  // The theme cards, shared by Settings → Appearance and the first-run
  // setup. Styles: `.themes` / `.theme` in settings.css.
  import type { Theme } from "$lib/api";

  let { value, onchoose }: { value: Theme; onchoose: (t: Theme) => void } = $props();

  // Each theme's name and preview colours: background, panel, accent, text.
  const themes: { id: Theme; name: string; colors: [string, string, string, string] }[] = [
    { id: "system", name: "Match device", colors: ["#f1f1f4", "#1c1c21", "#4f8cff", "#18181b"] },
    { id: "dark", name: "Dark", colors: ["#0f0f12", "#1c1c21", "#4f8cff", "#ececf0"] },
    { id: "light", name: "Light", colors: ["#f1f1f4", "#ffffff", "#2f6fe4", "#18181b"] },
    { id: "gray", name: "Gray", colors: ["#34363a", "#26282b", "#7aa7ff", "#eceef1"] },
    { id: "contrast", name: "High contrast", colors: ["#000000", "#000000", "#ffd400", "#ffffff"] },
    { id: "winamp", name: "Classic Winamp", colors: ["#000000", "#292937", "#d8b048", "#00ff00"] },
  ];
</script>

<div class="themes">
  {#each themes as t (t.id)}
    <button class="theme" class:on={value === t.id} onclick={() => onchoose(t.id)} aria-pressed={value === t.id}>
      <span class="swatch" style="background: {t.colors[0]}; border-color: {t.colors[2]}">
        <span class="side" style="background: {t.colors[1]}"></span>
        <span class="lines">
          <span style="background: {t.colors[3]}"></span>
          <span style="background: {t.colors[3]}; opacity: 0.6"></span>
          <span style="background: {t.colors[2]}"></span>
        </span>
      </span>
      <span class="tname">{t.name}</span>
    </button>
  {/each}
</div>
{#if value === "system"}<p class="desc">Follows the device: light by day, dark by night, whatever the computer is set to.</p>{/if}
