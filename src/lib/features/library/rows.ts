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
