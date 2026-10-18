<script lang="ts">
  import { onMount } from "svelte";
  import { coreVersion } from "$lib/api";

  let version = $state("…");

  onMount(async () => {
    version = await coreVersion();
  });
</script>

<main>
  <h1>Krate</h1>
  <p>core v{version}</p>
</main>

<style>
  :global(body) {
    margin: 0;
    font-family: system-ui, sans-serif;
    background: #111;
    color: #ddd;
  }
  main {
    display: grid;
    place-content: center;
    height: 100vh;
    text-align: center;
  }
  p {
    color: #777;
  }
</style>
