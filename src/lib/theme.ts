// Applying the colour theme (defined in themes.css). The choice is saved in
// OpenCrate's settings; a copy in localStorage lets the window start in the
// right theme before the settings have loaded.
import type { Theme } from "$lib/api";

const KEY = "krate-theme";

export function applyTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // Storage unavailable: the theme still applies for this session.
  }
}

/** Apply the last-used theme immediately (before settings load). */
export function applyCachedTheme() {
  try {
    const t = localStorage.getItem(KEY);
    if (t) document.documentElement.dataset.theme = t;
  } catch {
    // Ignore; settings will set it shortly.
  }
}
