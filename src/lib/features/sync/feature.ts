// The Sync feature: Rekordbox → Engine DJ.
import type { FeatureUI } from "$lib/features/types";
import { flash, track } from "$lib/status.svelte";
import { syncAuto } from "./api";
import SyncSettings from "./SyncSettings.svelte";
import SyncTab from "./SyncTab.svelte";

const sync: FeatureUI = {
  id: "sync",
  tab: { label: "Sync", order: 20, component: SyncTab },
  settingsPages: [{ id: "sync", name: "Sync", hint: "Primary library, automatic sync, changes made in both", order: 45, component: SyncSettings }],
  // Automatic sync: Rekordbox (the primary library) was just closed.
  init: () => {
    window.addEventListener("krate:app-closed", async (e) => {
      if (!(e as CustomEvent<{ rekordbox: boolean }>).detail.rekordbox) return;
      try {
        const r = await track("Checking Rekordbox for changes to sync…", syncAuto());
        if (!r) return;
        flash(r.message, 12000);
        if (r.synced) window.dispatchEvent(new Event("krate:libraries-changed"));
      } catch (err) {
        flash(`Automatic sync failed: ${err}`, 12000);
      }
    });
  },
};
export default sync;
