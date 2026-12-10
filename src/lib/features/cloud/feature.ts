// The cloud feature: backups of OpenCrate's and the DJ apps' libraries in a
// synced folder or Dropbox (Settings → Cloud).
import type { FeatureUI } from "$lib/features/types";
import { flash } from "$lib/status.svelte";
import { cloudStartupNote } from "./api";
import CloudSettings from "./CloudSettings.svelte";

const cloud: FeatureUI = {
  id: "cloud",
  settingsPages: [{ id: "cloud", name: "Cloud", hint: "Backups in Dropbox or a folder", order: 48, component: CloudSettings }],
  // A restore chosen before the last quit happened while starting: say so.
  init: () => {
    void cloudStartupNote().then((note) => {
      if (note) flash(note, 20000);
    });
  },
};
export default cloud;
