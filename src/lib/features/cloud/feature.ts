// The cloud feature: backups of OpenCrate's and the DJ apps' libraries (and
// the music) in a synced folder, a cloud service or a server (Settings →
// Cloud), by hand and by itself, with a mark next to each library that is
// backed up.
import { listen } from "@tauri-apps/api/event";
import { addSourceMark } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import { flash, setBackgroundActivity } from "$lib/status.svelte";
import { cloudStartupNote, cloudStop } from "./api";
import CloudMark from "./CloudMark.svelte";
import CloudSettings from "./CloudSettings.svelte";
import SetupCloud from "./SetupCloud.svelte";
import { refreshStatus } from "./state.svelte";

const cloud: FeatureUI = {
  id: "cloud",
  settingsPages: [{ id: "cloud", name: "Cloud", hint: "Backups in the cloud or a folder", order: 48, component: CloudSettings }],
  setupSteps: [{ id: "cloud", title: "Cloud backup", blurb: "A copy somewhere other than this computer.", order: 43, component: SetupCloud }],
  init: () => {
    // A restore chosen before the last quit happened while starting: say so.
    void cloudStartupNote().then((note) => {
      if (note) flash(note, 20000);
    });
    addSourceMark(CloudMark);
    // An automatic backup: background work with a stop button (it's safe to
    // quit during it, so it isn't asked about).
    void listen<string | null>("cloud-auto", (e) =>
      setBackgroundActivity(e.payload ? `${e.payload}…` : "", () => void cloudStop("auto"), null, "cloud"),
    );
    void listen("cloud-status-changed", () => refreshStatus());
    // Something changed in a library: its checkmark may no longer be true.
    for (const name of ["krate:libraries-changed", "krate:tracks-changed", "krate:playlists-reload", "krate:sources-reload"]) {
      window.addEventListener(name, () => refreshStatus(3000));
    }
    // Not at startup itself: the first screen comes first.
    refreshStatus(4000);
  },
};
export default cloud;
