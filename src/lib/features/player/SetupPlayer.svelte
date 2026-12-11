<script lang="ts">
  // Setup step: the player's decks and start-up (Settings → Player & mixer).
  import type { EqControls, PlayerLayout, PlayerStart } from "$lib/api";
  import type { SetupStepProps } from "$lib/features/types";
  import { changeLayout, deckCount, view } from "./playback.svelte";

  let { settings, save }: SetupStepProps = $props();

  // Bumped when a choice is turned down, so the radios show the old one again.
  let refused = $state(0);
  async function setDecks(player_layout: PlayerLayout) {
    if (!(await changeLayout(player_layout))) return void refused++;
    save({ ...settings, player_layout });
  }
  function setStart(player_start: PlayerStart) {
    save({ ...settings, player_start });
  }
  function setEq(eq_controls: EqControls) {
    view.eqControls = eq_controls;
    save({ ...settings, eq_controls });
  }
</script>

<section>
  {#key refused}
    <label class="option first">
      <input type="radio" name="decks" checked={deckCount(settings.player_layout) === 1} onchange={() => setDecks("single")} />
      <span><b>1 deck</b><span class="desc">One deck with the full waveform, hot cues and scratching.</span></span>
    </label>
    <label class="option">
      <input type="radio" name="decks" checked={settings.player_layout === "double"} onchange={() => setDecks("double")} />
      <span><b>2 decks</b><span class="desc">Two decks with their waveforms stacked, for mixing.</span></span>
    </label>
    <label class="option">
      <input type="radio" name="decks" checked={settings.player_layout === "quad"} onchange={() => setDecks("quad")} />
      <span><b>4 decks</b><span class="desc">Four decks around a mixer, the waveforms two by two.</span></span>
    </label>
  {/key}
  <div class="field">
    <b>When OpenCrate starts</b>
    <select value={settings.player_start} onchange={(e) => setStart(e.currentTarget.value as PlayerStart)}>
      <option value="maximized">Open the player</option>
      <option value="minimized">Keep the player minimized</option>
      <option value="remember">The way you left it</option>
    </select>
  </div>
  <div class="field">
    <b>EQ</b>
    <select value={settings.eq_controls} onchange={(e) => setEq(e.currentTarget.value as EqControls)}>
      <option value="knobs">Knobs</option>
      <option value="buttons">Kill buttons</option>
    </select>
  </div>
</section>
