// Display state shared by several features (track list, decks, Settings).
import { getSettings } from "$lib/api";

export const ui = $state({
  /** Album art in the track list and on decks (Settings → Appearance). */
  showArtwork: true,
  /** Track list row height (Settings → Appearance). */
  rowHeight: 24,
  /** The track selected in the track list. */
  selectedTrackId: null as number | null,
});

/** Read the saved display settings (once, at startup). */
export async function loadUi() {
  try {
    const s = await getSettings();
    ui.showArtwork = s.show_artwork;
    ui.rowHeight = s.row_height;
  } catch {
    // Defaults stay.
  }
}
