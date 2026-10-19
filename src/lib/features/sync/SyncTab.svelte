<script lang="ts">
  import type { TabProps } from "$lib/features/types";
  import SyncView from "./SyncView.svelte";
  let { ctx }: TabProps = $props();
</script>

<SyncView onshowbackups={() => ctx.show("backups")} onsynced={ctx.refreshLibraries} />
