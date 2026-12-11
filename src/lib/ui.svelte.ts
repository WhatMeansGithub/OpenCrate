// Display state shared by several features (track list, decks, Settings).
import { getSettings, type EngineProfileStyle, type ListWavePlace, type ListWaveShape, type WaveformStyle } from "$lib/api";

export const ui = $state({
  /** Album art in the track list and on decks (Settings → Appearance). */
  showArtwork: true,
  /** Track list row height (Settings → Appearance). */
  rowHeight: 24,
  /** The track list's waveform previews (Settings → Appearance). */
  listWave: { place: "behind" as ListWavePlace, style: "blue" as WaveformStyle, shape: "full" as ListWaveShape },
  /** The Engine DJ profile editor's look (Settings → Appearance). */
  engineStyle: "own" as EngineProfileStyle,
  /** How keys are shown: "original" | "sharps" | "flats" | "open" | "camelot" (Settings → Analysis). */
  keyNotation: "original",
  /** Performance mode (Player header): the player on top of the library,
   * without the tab bar. */
  performance: false,
  /** How many decks the player shows (1, 2 or 4). */
  deckCount: 1,
  /** The track selected in the track list. */
  selectedTrackId: null as number | null,
  /** Which list a DJ controller's library knob moves in (Settings → Controllers).
   * The sidebar and the track list act on the `krate:browse` window event. */
  browseFocus: "tracks" as "tracks" | "playlists",
  /** Files played in the player this session (shown in the played colour). */
  played: new Set<string>(),
});

/** Mark a track (its file) as played this session. */
export function markPlayed(location: string) {
  if (!ui.played.has(location)) ui.played = new Set(ui.played).add(location);
}

/** Read the saved display settings (once, at startup). */
export async function loadUi() {
  try {
    const s = await getSettings();
    ui.performance = s.player_performance;
    ui.deckCount = s.player_layout === "quad" ? 4 : s.player_layout === "double" ? 2 : 1;
    ui.showArtwork = s.show_artwork;
    ui.rowHeight = s.row_height;
    ui.engineStyle = s.engine_profile_style;
    ui.keyNotation = s.key_notation;
    ui.listWave = { place: s.list_wave_place, style: s.list_wave_style, shape: s.list_wave_shape };
  } catch {
    // Defaults stay.
  }
}
