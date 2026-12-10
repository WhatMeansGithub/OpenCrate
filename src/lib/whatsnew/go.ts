// Where a changelog link into the app (`app:…`) leads: a tab ("sync",
// "backups", "library"), a Settings page ("settings/cloud") or "setup".
export function goTo(target: string) {
  const [tab, page] = target.split("/");
  if (tab === "setup") {
    window.dispatchEvent(new Event("krate:run-setup"));
    return;
  }
  if (page) {
    // Settings reads this when it opens; the event reaches it if it's open.
    try {
      localStorage.setItem("krate-settings-page", page);
    } catch {
      // Storage unavailable: Settings opens where it was.
    }
    window.dispatchEvent(new CustomEvent("krate:settings-page", { detail: page }));
  }
  window.dispatchEvent(new CustomEvent("krate:show-tab", { detail: tab }));
}
