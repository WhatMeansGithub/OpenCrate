<script lang="ts">
  import type { TabProps } from "$lib/features/types";
  import CleanupView from "./CleanupView.svelte";
  let { ctx }: TabProps = $props();
</script>

<CleanupView onchanged={ctx.refreshLibraries} onshowbackups={() => ctx.show("backups", "tags")} />
