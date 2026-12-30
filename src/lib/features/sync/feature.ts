// The Sync feature: Rekordbox → Engine DJ.
import type { FeatureUI } from "$lib/features/types";
import { outboxFlush } from "$lib/api";
import { flash, track } from "$lib/status.svelte";
import { syncAuto, syncPullData } from "./api";
import SetupLibraries from "./SetupLibraries.svelte";
import SyncSettings from "./SyncSettings.svelte";
import SyncTab from "./SyncTab.svelte";

const sync: FeatureUI = {
  id: "sync",
  tab: { label: "Sync", order: 20, component: SyncTab },
  setupSteps: [{ id: "libraries", title: "Your libraries", blurb: "One library or separate ones?", order: 10, component: SetupLibraries }],
  settingsPages: [{ id: "sync", name: "Sync", hint: "Primary library, automatic sync, changes made in both", order: 45, component: SyncSettings }],
  // Automatic sync: Rekordbox (the primary library) was just closed.
  init: () => {
    // Changes made in OpenCrate that wait for Rekordbox / Engine DJ to be closed.
    const passOn = async () => {
      try {
        const r = await outboxFlush();
        if (r.saved_in.length) {
          flash(`Changes passed on to ${r.saved_in.join(" and ")}`, 8000);
          window.dispatchEvent(new Event("krate:libraries-changed"));
        }
        if (r.pulled.length) {
          flash(`Playlist changes made in ${r.pulled.join(" and ")} taken into OpenCrate`, 8000);
          window.dispatchEvent(new Event("krate:sources-reload"));
          window.dispatchEvent(new Event("krate:playlists-reload"));
          window.dispatchEvent(new Event("krate:libraries-changed"));
        }
        if (r.notes.length) flash(r.notes.join(". "), 12000);
        if (r.failed.length) flash(`Couldn't pass changes on to ${r.failed.join("; ")}`, 12000);
      } catch {
        // Nothing waiting, or the library is busy: tried again next time.
      }
    };
    // Song changes made in the libraries come into OpenCrate (ratings, track info, cues, grids, new songs).
    const pullData = async () => {
      try {
        const r = await track("Checking Rekordbox and Engine DJ for changes…", syncPullData());
        if (r.changes > 0) {
          flash(`${r.changes} change${r.changes === 1 ? "" : "s"} made in ${r.libraries.join(" and ")} taken into OpenCrate`, 8000);
          window.dispatchEvent(new Event("krate:tracks-changed"));
          window.dispatchEvent(new Event("krate:sources-reload"));
          window.dispatchEvent(new Event("krate:libraries-changed"));
        }
      } catch {
        // Not set up, or the library is busy: tried again next time.
      }
    };
    void passOn().then(() => pullData());
    window.addEventListener("krate:app-closed", () => void passOn().then(() => pullData()));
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
