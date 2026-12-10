// The changelog (CHANGELOG.md, bundled into the app) and a tiny renderer for
// it. The renderer only understands what the changelog uses - headings,
// bullet lists, **bold**, `code`, links and links into the app
// (`[Open Sync](app:sync)`, see go.ts; the release script strips those) - and escapes everything else,
// so text from the update server can't inject markup.
import changelog from "../../../CHANGELOG.md?raw";

/** One version's section of the bundled changelog ("" if there's none). */
export function changesFor(version: string): string {
  const lines = changelog.split("\n");
  const start = lines.findIndex((l) => l.trim() === `## ${version}`);
  if (start < 0) return "";
  const end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
  return lines
    .slice(start + 1, end < 0 ? undefined : end)
    .join("\n")
    .trim();
}

const escape = (s: string) =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

function inline(text: string): string {
  return escape(text)
    .replace(/\*\*(.+?)\*\*/g, "<b>$1</b>")
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\[([^\]]+)\]\(app:([a-z][a-z/_-]*)\)/g, '<a href="#" data-app="$2">$1 →</a>')
    .replace(/\[([^\]]+)\]\((https:\/\/[^)\s]+)\)/g, '<a href="$2" target="_blank" rel="noreferrer">$1</a>')
    .replace(/(^|\s)(https:\/\/[^\s<]+)/g, '$1<a href="$2" target="_blank" rel="noreferrer">$2</a>');
}

/** Changelog markdown → HTML (safe: see above). */
export function render(md: string): string {
  const out: string[] = [];
  let item: string | null = null;
  let inList = false;
  const flushItem = () => {
    if (item !== null) out.push(`<li>${inline(item)}</li>`);
    item = null;
  };
  const closeList = () => {
    flushItem();
    if (inList) out.push("</ul>");
    inList = false;
  };
  for (const raw of md.split("\n")) {
    const line = raw.trimEnd();
    if (/^-\s+/.test(line)) {
      flushItem();
      if (!inList) out.push("<ul>");
      inList = true;
      item = line.replace(/^-\s+/, "");
    } else if (item !== null && /^\s+\S/.test(line)) {
      item += " " + line.trim(); // wrapped bullet
    } else if (/^#{2,4}\s/.test(line)) {
      closeList();
      out.push(`<h4>${inline(line.replace(/^#+\s+/, ""))}</h4>`);
    } else if (line.trim() === "" || line.trim() === "---") {
      closeList();
    } else {
      closeList();
      out.push(`<p>${inline(line)}</p>`);
    }
  }
  closeList();
  return out.join("");
}
