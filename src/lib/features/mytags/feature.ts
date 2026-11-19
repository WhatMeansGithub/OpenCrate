// The custom tags feature: your own tags on songs. Right-click → Tags in the
// track list, a Tags column, and Settings → Tags to rename or delete them.
import { addTrackSubmenu } from "$lib/features/library/actions";
import type { MenuItem } from "$lib/ContextMenu.svelte";
import type { FeatureUI } from "$lib/features/types";
import { flash } from "$lib/status.svelte";
import { mytagsCreate, mytagsForTracks, mytagsList, mytagsSet } from "./api";
import { addEditSection } from "$lib/editSections";
import TagsRow from "./TagsRow.svelte";
import TagsSettings from "./TagsSettings.svelte";

const changed = () => window.dispatchEvent(new Event("krate:libraries-changed"));

async function apply(trackIds: number[], add: number[], remove: number[]) {
  try {
    await mytagsSet(trackIds, add, remove);
    changed();
  } catch (e) {
    flash(`Couldn't change the tags: ${e}`, 10000);
  }
}

async function items(_trackId: number, trackIds: number[], x: number, y: number): Promise<MenuItem[]> {
  const out: MenuItem[] = [];
  try {
    const [tags, per] = await Promise.all([mytagsList(), mytagsForTracks(trackIds)]);
    const have = new Map<number, number>();
    for (const t of per) for (const id of t.tag_ids) have.set(id, (have.get(id) ?? 0) + 1);
    for (const tag of tags) {
      const n = have.get(tag.id) ?? 0;
      const all = n === trackIds.length && n > 0;
      const mark = all ? "✓ " : n > 0 ? "– " : "   ";
      out.push({
        label: mark + tag.name,
        hint: all ? "Click to take it off" : n > 0 ? "Some of the selected songs have it: click to add it to all" : undefined,
        action: () => void apply(trackIds, all ? [] : [tag.id], all ? [tag.id] : []),
      });
    }
  } catch (e) {
    flash(`Couldn't read the tags: ${e}`, 10000);
  }
  out.push({
    label: "New tag…",
    action: () =>
      window.dispatchEvent(
        new CustomEvent("krate:ask-name", {
          detail: {
            x,
            y,
            title: "New tag",
            value: "",
            done: async (name: string) => {
              try {
                const tag = await mytagsCreate(name);
                await apply(trackIds, [tag.id], []);
              } catch (e) {
                flash(`Couldn't make the tag: ${e}`, 10000);
              }
            },
          },
        }),
      ),
  });
  return out;
}

const mytags: FeatureUI = {
  id: "mytags",
  settingsPages: [{ id: "mytags", name: "Tags", hint: "Your own tags: rename, delete", order: 32, component: TagsSettings }],
  init: () => {
    addEditSection({ id: "mytags", component: TagsRow });
    addTrackSubmenu({
      label: (ids) => (ids.length > 1 ? `Tags (${ids.length} songs)` : "Tags"),
      hint: () => "Your own tags (search for #tagname)",
      items,
    });
  },
};
export default mytags;
