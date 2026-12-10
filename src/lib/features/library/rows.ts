// Track list density: one setting (row height) drives the text and album
// art size, so the list and the Settings preview look the same.

export const ROW_MIN = 18;
export const ROW_MAX = 40;
export const ROW_DEFAULT = 24;

/** CSS variables for rows `height` px tall. */
export function rowVars(height: number): string {
  // 13 px text at 28 px rows; smaller rows get smaller text.
  const font = Math.min(15, Math.max(11, 13 + (height - 28) * 0.2));
  const art = Math.max(12, height - 6);
  return `--row-h: ${height}px; --row-font: ${font.toFixed(1)}px; --row-art: ${art}px`;
}

/** Made-up tracks for previews of the list's look. */
export const SAMPLE_ROWS = [
  { title: "Laguna", artist: "Deepcast", bpm: "122.0", key: "8A", time: "6:41", hue: 200 },
  { title: "10AM V6 Pre-master", artist: "Unknown Artist", bpm: "134.0", key: "11B", time: "5:58", hue: 30 },
  { title: "Night Drive (Extended Mix)", artist: "Someone & Another", bpm: "124.0", key: "5A", time: "7:12", hue: 300 },
  { title: "Warehouse Tool", artist: "Label Artist", bpm: "128.0", key: "2A", time: "6:05", hue: 120 },
];
