<script lang="ts">
  // Setup step: are OpenCrate and the DJ apps one library or separate ones?
  // "One library" is the Settings → Sync "Keep everything in step" switch plus
  // Tidy writing into Rekordbox and Engine DJ.
  import { onMount } from "svelte";
  import type { SetupStepProps } from "$lib/features/types";
  import { syncMirrorGet, syncMirrorSet, syncPullGet, syncPullSet, syncPushGet, syncPushSet } from "./api";

  let { settings, save, fresh }: SetupStepProps = $props();

  let together = $state<boolean | null>(null);
  let error = $state("");

  onMount(async () => {
    try {
      if (fresh) {
        // Nothing is imported yet, so the recommended choice can be applied
        // right away: Next without touching anything keeps it.
        await choose(true);
      } else {
        const [push, pull, mirror] = await Promise.all([syncPushGet(), syncPullGet(), syncMirrorGet()]);
        together = push && pull && mirror;
      }
    } catch (e) {
      error = String(e);
    }
  });

  async function choose(on: boolean) {
    error = "";
    try {
      await syncPushSet(on);
      await syncPullSet(on);
      await syncMirrorSet(on);
      if (on) await save({ ...settings, write_rekordbox_db: true, write_engine_db: true });
      together = on;
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if error}<p class="banner error">{error}</p>{/if}
<section>
  <label class="option first">
    <input type="radio" name="together" checked={together === true} onchange={() => choose(true)} />
    <span>
      <b>OpenCrate is my main library (recommended)</b>
      <span class="desc">
        Changes you make in OpenCrate, Rekordbox or Engine DJ show up in the other two, deletions included, and
        fixes like tags and artwork go everywhere without asking which library. Every write is backed up first.
      </span>
    </span>
  </label>
  <label class="option">
    <input type="radio" name="together" checked={together === false} onchange={() => choose(false)} />
    <span>
      <b>Keep my DJ apps separate</b>
      <span class="desc">Nothing is passed between libraries by itself; you sync by hand (Sync tab) and choose a library when you tidy.</span>
    </span>
  </label>
  <p class="desc">Importing your libraries comes next: pick one and press Import on the start screen. OpenCrate only reads them.</p>
</section>
