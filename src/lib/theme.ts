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

const ACCENT_KEY = "krate-accent";

/** Text that reads on `hex`: black on light colours, white on dark ones. */
function textOn(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const lin = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b) > 0.4 ? "#000000" : "#ffffff";
}

/** Use `hex` (#rrggbb) as the accent colour on top of the theme, or the
 * theme's own for "". The faint highlight of tabs follows from it (themes.css). */
export function applyAccent(hex: string) {
  const root = document.documentElement;
  if (/^#[0-9a-fA-F]{6}$/.test(hex)) {
    root.dataset.accent = "";
    root.style.setProperty("--accent", hex);
    root.style.setProperty("--accent-text", textOn(hex));
  } else {
    delete root.dataset.accent;
    root.style.removeProperty("--accent");
    root.style.removeProperty("--accent-text");
  }
  try {
    localStorage.setItem(ACCENT_KEY, /^#[0-9a-fA-F]{6}$/.test(hex) ? hex : "");
  } catch {
    // Storage unavailable: the accent still applies for this session.
  }
}

/** The last-used accent immediately (before settings load). */
export function applyCachedAccent() {
  try {
    const c = localStorage.getItem(ACCENT_KEY);
    if (c) applyAccent(c);
  } catch {
    // Ignore; settings will set it shortly.
  }
}
