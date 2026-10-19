// Saving settings from anywhere: merged into the current ones, so a feature
// only names what it changes.
import { getSettings, setSettings, type Settings } from "$lib/api";

export async function saveSettings(patch: Partial<Settings>) {
  try {
    const s = await getSettings();
    await setSettings({ ...s, ...patch });
  } catch {
    // Still applies for this session.
  }
}
