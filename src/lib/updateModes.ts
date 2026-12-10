// The choices for how updates arrive (Settings → General and the setup).
import type { UpdateMode } from "$lib/api";

export const updateModes: [UpdateMode, string, string][] = [
  ["auto", "Install updates automatically", "Downloads new versions in the background and installs them when you quit OpenCrate."],
  ["notify", "Tell me about updates", "Shows a banner when a new version is out; you decide when to install it."],
  ["off", "Don't check for updates", "OpenCrate never looks for new versions. Use Check now to look yourself."],
];
