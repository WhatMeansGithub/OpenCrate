// The library screen's layout: sidebar width (or collapsed) and the track
// list's column order and widths. Saved in OpenCrate's settings.
import { getSettings } from "$lib/api";
import { saveSettings } from "$lib/settings";

export const SIDEBAR_DEFAULT = 260;
export const SIDEBAR_MIN = 170;
export const SIDEBAR_MAX = 480;
export const COLUMN_MIN = 40;

export const layout = $state({
  sidebarWidth: SIDEBAR_DEFAULT,
  sidebarCollapsed: false,
  /** Column keys in display order ([] = default order). */
  columnOrder: [] as string[],
  /** Widths in px of columns the user resized. */
  columnWidths: {} as Record<string, number>,
  /** Hidden column keys (null = the standard set, see DEFAULT_HIDDEN). */
  hiddenColumns: null as string[] | null,
});

/** Columns that start hidden (right-click the column headers to show them). */
export const DEFAULT_HIDDEN = ["bitrate", "label", "comment", "tags"];

export function hiddenColumns(): string[] {
  return layout.hiddenColumns ?? DEFAULT_HIDDEN;
}

export function setColumnShown(key: string, shown: boolean) {
  const rest = hiddenColumns().filter((k) => k !== key);
  layout.hiddenColumns = shown ? rest : [...rest, key];
  saveLayout();
}

let loaded = false;

export async function loadLayout() {
  try {
    const s = await getSettings();
    if (s.library_layout) {
      const saved = JSON.parse(s.library_layout);
      if (typeof saved.sidebarWidth === "number")
        layout.sidebarWidth = Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, saved.sidebarWidth));
      layout.sidebarCollapsed = saved.sidebarCollapsed === true;
      if (Array.isArray(saved.columnOrder)) layout.columnOrder = saved.columnOrder.filter((k: unknown) => typeof k === "string");
      if (Array.isArray(saved.hiddenColumns))
        layout.hiddenColumns = saved.hiddenColumns.filter((k: unknown) => typeof k === "string");
      if (saved.columnWidths && typeof saved.columnWidths === "object") {
        for (const [k, v] of Object.entries(saved.columnWidths)) {
          if (typeof v === "number" && v >= COLUMN_MIN) layout.columnWidths[k] = Math.round(v);
        }
      }
    }
  } catch {
    // Defaults.
  }
  loaded = true;
}

let timer: ReturnType<typeof setTimeout> | undefined;

/** Save the layout (debounced, so dragging doesn't write constantly). */
export function saveLayout() {
  if (!loaded) return;
  clearTimeout(timer);
  timer = setTimeout(() => {
    void saveSettings({ library_layout: JSON.stringify(layout) });
  }, 400);
}
