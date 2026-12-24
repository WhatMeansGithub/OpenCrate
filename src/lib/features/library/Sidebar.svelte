<script lang="ts" module>
  import type { PlaylistRow as Row } from "$lib/api";

  interface Node {
    playlist: Row;
    children: Node[];
  }

  // Kept at module level, so open folders survive the sidebar being hidden
  // or the library screen being left and reopened.
  /** Playlist trees per library, with the import they were read from. */
  let trees = $state(new Map<number, { importedAt: number; nodes: Node[] }>());
  /** Open libraries ("s<id>") and folders ("f<library id>:<path>"). */
  let expanded = $state(new Set<string>());
</script>

<script lang="ts">
  // Imported libraries, each with its playlist tree. Selecting a library
  // shows all its tracks; selecting a playlist shows just that playlist.
  import { canEditPlaylists, deviceEject, devices as listDevices, isDevice, listPlaylists, type Device, type PathEdit, type PlaylistRow, type Source } from "$lib/api";
  import { drag, dragScroll, dragSource, dropZone } from "$lib/drag.svelte";
  import { ui } from "$lib/ui.svelte";
  import { flash, track } from "$lib/status.svelte";
  import { untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { ask } from "$lib/dialog.svelte";
  import ContextMenu, { type MenuItem } from "$lib/ContextMenu.svelte";
  import { sourceMarks } from "./actions";
  import { inOrder, moveLibrary, savedOrder } from "./order";
  import { savePlaylistEdits } from "./playlistEdits";
  import SmartEditor from "./SmartEditor.svelte";
  import { smartDelete, smartList, smartUpdate, type SmartPlaylist } from "./smartApi";

  interface Props {
    sources: Source[];
    selectedSource: number | null;
    selectedPlaylist: number | null;
    /** The open smart playlist (instead of a playlist). */
    selectedSmart?: number | null;
    onselectsmart?: (sourceId: number, smartId: number) => void;
    onselect: (sourceId: number, playlistId: number | null) => void;
    onremove: (source: Source) => void;
    /** Add music to OpenCrate's own library (file / folder pickers). */
    onaddmusic: (mode: "files" | "folder" | "playlists", intoPlaylist?: string) => void;
    /** Hide the sidebar. */
    oncollapse?: () => void;
    /** A stick's libraries were read, changed or went away. */
    ondevices?: () => void;
  }
  let { sources, selectedSource, selectedPlaylist, selectedSmart = null, onselectsmart, onselect, onremove, onaddmusic, oncollapse, ondevices }: Props = $props();

  // ---- Devices (USB sticks), checked every few seconds while visible ----

  let devices: Device[] = $state([]);
  let ejecting = $state("");
  let order = $state(savedOrder());
  const libraries = $derived(inOrder(sources.filter((s) => !isDevice(s)), order));
  /** Where a dragged library would go: above or below this one. */
  let libraryOver: { id: number; below: boolean } | null = $state(null);
  /** Above the upper half of a library's own row, else below the whole of it
   * (its open playlists included). */
  const isBelow = (y: number, node: HTMLElement) => {
    const row = (node.firstElementChild ?? node).getBoundingClientRect();
    return y >= row.top + row.height / 2;
  };
  const byId = (id: number | null) => (id === null ? undefined : sources.find((s) => s.id === id));

  async function checkDevices() {
    if (document.visibilityState !== "visible" || ejecting) return;
    const next = await listDevices().catch(() => null);
    if (!next) return;
    devices = next;
    // Reload the page's libraries when the stick libraries differ from them.
    const ids = next.flatMap((d) => [d.rekordbox, d.rekordbox_legacy, d.engine]).filter((i): i is number => i !== null);
    const known = sources.filter(isDevice);
    const stale =
      ids.length !== known.length ||
      ids.some((id) => !known.some((s) => s.id === id)) ||
      next.some((d) => (d.rekordbox !== null && !byId(d.rekordbox)) || (d.rekordbox_legacy !== null && !byId(d.rekordbox_legacy)));
    if (stale || next.some((d) => d.changed)) ondevices?.();
  }

  // Right away, when a drive is plugged in or out (OpenCrate's drive watcher),
  // and when the window is back in front (a stick written meanwhile);
  // every 30 s as a fallback.
  let checking = false;
  async function checkSoon() {
    if (checking) return;
    checking = true;
    try {
      await checkDevices();
    } finally {
      checking = false;
    }
  }
  $effect(() => {
    void checkSoon();
    const timer = setInterval(checkSoon, 30_000);
    const onShow = () => void checkSoon();
    let unlisten: (() => void) | undefined;
    let gone = false;
    void listen("drives-changed", onShow).then((u) => (gone ? u() : (unlisten = u)));
    window.addEventListener("focus", onShow);
    document.addEventListener("visibilitychange", onShow);
    // Another screen wrote to or ejected a stick.
    window.addEventListener("krate:devices-changed", onShow);
    return () => {
      clearInterval(timer);
      gone = true;
      unlisten?.();
      window.removeEventListener("focus", onShow);
      window.removeEventListener("krate:devices-changed", onShow);
      document.removeEventListener("visibilitychange", onShow);
    };
  });

  async function eject(d: Device) {
    ejecting = d.root;
    try {
      await track(`Ejecting ${d.name}…`, deviceEject(d.root));
      flash(`${d.name} was ejected: you can unplug it now.`, 8000);
      devices = devices.filter((x) => x.root !== d.root);
      ondevices?.();
    } catch (e) {
      flash(`Couldn't eject ${d.name}: ${e}`, 8000);
    } finally {
      ejecting = "";
    }
  }

  const size = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(0)} GB` : `${Math.round(b / 1e6)} MB`);

  type TreeNode = Node;

  function buildTree(rows: PlaylistRow[]): TreeNode[] {
    const nodes = new Map(rows.map((p) => [p.id, { playlist: p, children: [] as TreeNode[] }]));
    const roots: TreeNode[] = [];
    // Rows arrive ordered by position, so children stay in order.
    for (const node of nodes.values()) {
      const parent = node.playlist.parent_id !== null ? nodes.get(node.playlist.parent_id) : undefined;
      (parent ? parent.children : roots).push(node);
    }
    return roots;
  }

  /** Read a library's playlists (again). */
  async function loadTree(source: Source) {
    const rows = await listPlaylists(source.id);
    trees = new Map(trees).set(source.id, { importedAt: source.imported_at, nodes: buildTree(rows) });
  }

  async function toggle(key: string, source?: Source) {
    const next = new Set(expanded);
    if (next.has(key)) {
      next.delete(key);
    } else {
      next.add(key);
      if (source && !trees.has(source.id)) await loadTree(source);
    }
    expanded = next;
  }

  // Libraries that were re-imported get their playlists read again (open
  // ones right away); removed ones are forgotten.
  $effect(() => {
    for (const [id, tree] of trees) {
      const source = sources.find((s) => s.id === id);
      if (!source) {
        const next = new Map(trees);
        next.delete(id);
        trees = next;
      } else if (source.imported_at !== tree.importedAt) {
        if (expanded.has(`s${id}`)) void loadTree(source);
        else {
          const next = new Map(trees);
          next.delete(id);
          trees = next;
        }
      }
    }
  });

  // ---- Smart playlists (saved rules; listed under their library's playlists) ----

  let smarts = $state(new Map<number, SmartPlaylist[]>());
  /** The editor: a new smart playlist for `sourceId`, or `existing` changed. */
  let smartEditor: { sourceId: number; existing?: SmartPlaylist } | null = $state(null);

  async function loadSmarts(sourceId: number) {
    const rows = await smartList(sourceId).catch(() => null);
    if (rows) smarts = new Map(smarts).set(sourceId, rows);
  }
  // Read for libraries as they are opened; again when something changed.
  $effect(() => {
    for (const s of libraries) if (expanded.has(`s${s.id}`) && !untrack(() => smarts.has(s.id))) void loadSmarts(s.id);
  });
  $effect(() => {
    const reload = () => {
      for (const id of smarts.keys()) void loadSmarts(id);
    };
    window.addEventListener("krate:libraries-changed", reload);
    window.addEventListener("krate:smart-changed", reload);
    return () => {
      window.removeEventListener("krate:libraries-changed", reload);
      window.removeEventListener("krate:smart-changed", reload);
    };
  });

  function smartMenu(e: MouseEvent, sp: SmartPlaylist) {
    e.preventDefault();
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: "Edit rules…", action: () => (smartEditor = { sourceId: sp.source_id, existing: sp }) },
        {
          label: "Rename…",
          action: () =>
            askName(e, "Rename", sp.name, async (name) => {
              try {
                await smartUpdate(sp.id, name, sp.match_all, sp.rules);
                await loadSmarts(sp.source_id);
              } catch (err) {
                flash(`Couldn't rename: ${err}`, 8000);
              }
            }),
        },
        { label: "Delete smart playlist…", action: () => void deleteSmart(sp) },
      ],
    };
  }

  async function deleteSmart(sp: SmartPlaylist) {
    const ok = await ask(`Delete the smart playlist "${sp.name}"? Only its rules go; no tracks are touched.`, {
      title: "Delete?",
      kind: "warning",
      okLabel: "Delete",
    });
    if (!ok) return;
    try {
      await smartDelete(sp.id);
      await loadSmarts(sp.source_id);
      if (selectedSmart === sp.id) onselect(sp.source_id, null);
    } catch (e) {
      flash(`Couldn't delete: ${e}`, 8000);
    }
  }

  function smartSaved(sp: SmartPlaylist) {
    expanded = new Set(expanded).add(`s${sp.source_id}`);
    void loadSmarts(sp.source_id);
    // An open list may have different rules now.
    window.dispatchEvent(new Event("krate:tracks-changed"));
    onselectsmart?.(sp.source_id, sp.id);
  }

  // ---- Editing playlists (Rekordbox's own library and Engine DJ) ----

  let menu: { x: number; y: number; items: MenuItem[] } | null = $state(null);
  /** The small box asking for a name. */
  let nameBox: { x: number; y: number; title: string; value: string; done: (name: string) => void } | null =
    $state(null);
  /** The row a dragged track or playlist is over ("<source>:<path>"). */
  let dropOver = $state("");
  // Where a dragged playlist would go relative to the row under the pointer:
  // above or below it, or into it (a folder's middle). Tracks always go into.
  type Where = "above" | "below" | "into";
  let dropWhere: Where = $state("into");
  /** Where the pointer at `y` is on a row: folders take the middle third. */
  function whereOn(y: number, node: HTMLElement, isFolder: boolean, open: boolean): Where {
    const r = node.getBoundingClientRect();
    const f = (y - r.top) / r.height;
    // Under an open folder's row is its first place inside.
    if (isFolder) return f < 0.3 ? "above" : f > 0.7 && !open ? "below" : "into";
    return f < 0.5 ? "above" : "below";
  }
  type Moving = { sourceId: number; path: string };
  /** Can the dragged playlist go into or below the row at `path`? Not into
   * another library, onto itself, or into its own folders. */
  const canMoveTo = (moving: Moving, source: Source, path: string) =>
    moving.sourceId === source.id && path !== moving.path && !path.startsWith(`${moving.path} / `);

  /** Drop the dragged playlist at the top of a library (`path` ""), into a
   * folder (first), or above / below a row; `prev` is the row's sibling
   * just above it ("" when it's the first). */
  function dropPlaylist(moving: Moving, source: Source, path: string, where: Where, prev: string) {
    const allowed = path === "" ? moving.sourceId === source.id : canMoveTo(moving, source, path);
    dropOver = "";
    if (!allowed) return;
    const name = moving.path.split(" / ").pop() ?? moving.path;
    const parentOf = (p: string) => (p.includes(" / ") ? p.slice(0, p.lastIndexOf(" / ")) : "");
    let parent: string;
    let after: string | undefined;
    if (path === "" || where === "into") {
      parent = path;
      after = undefined;
      if (path !== "") expanded = new Set(expanded).add(folderKey(source, path));
    } else {
      parent = parentOf(path);
      // Above a row = right below its sibling above (or first); a moved
      // playlist isn't its own anchor.
      after = where === "below" ? path : prev && prev !== moving.path ? prev : undefined;
      if (where === "above" && prev === moving.path) return; // already there
    }
    // Already right there: nothing to do.
    if (parentOf(moving.path) === parent && after === moving.path) return;
    void save(source, [{ kind: "move", path: moving.path, parent, after }], `Moved ${name}`);
  }

  const editable = canEditPlaylists;
  const join = (parent: string, name: string) => (parent ? `${parent} / ${name}` : name);

  function askName(e: MouseEvent, title: string, value: string, done: (name: string) => void) {
    nameBox = { x: e.clientX, y: e.clientY, title, value, done };
  }

  const folderKey = (source: Source, path: string) => `f${source.id}:${path}`;

  /** New playlist / folder in `parent` ("" = top level), right below the
   * sibling `after` if given. The folder it goes into is opened. */
  function createItems(e: MouseEvent, source: Source, parent: string, after?: string): MenuItem[] {
    const create = (folder: boolean) =>
      askName(e, folder ? "New folder" : "New playlist", "", async (name) => {
        const next = new Set(expanded).add(`s${source.id}`);
        if (parent) next.add(folderKey(source, parent));
        expanded = next;
        await save(source, [{ kind: "create", path: join(parent, name), folder, after }], folder ? "New folder" : "New playlist");
      });
    const items: MenuItem[] = [
      { label: "New playlist…", action: () => create(false) },
      { label: "New folder…", action: () => create(true) },
    ];
    // OpenCrate's own library is also where music comes in.
    if (source.kind === "opencrate" && !parent) {
      items.push(
        { label: "Add files…", action: () => onaddmusic("files"), hint: "Songs from anywhere on this computer" },
        { label: "Add folder…", action: () => onaddmusic("folder"), hint: "Everything inside, without making a playlist" },
        { label: "Add folder as playlist…", action: () => onaddmusic("playlists"), hint: "A playlist named after each folder" },
      );
    }
    return items;
  }

  /** Add music straight into one of OpenCrate's own playlists. */
  function addHereItems(path: string): MenuItem[] {
    return [
      { label: "Add files here…", action: () => onaddmusic("files", path), hint: "Into this playlist (and OpenCrate's library)" },
      { label: "Add folder here…", action: () => onaddmusic("folder", path), hint: "Everything inside, into this playlist" },
    ];
  }

  function nodeMenu(e: MouseEvent, source: Source, path: string, p: PlaylistRow) {
    if (!editable(source)) return;
    e.preventDefault();
    const items: MenuItem[] = p.is_folder ? createItems(e, source, path) : [];
    if (source.kind === "opencrate" && !p.is_folder) items.push(...addHereItems(path));
    items.push(
      {
        label: "Rename…",
        action: () =>
          askName(e, "Rename", p.name, (name) => save(source, [{ kind: "rename", path, name }], "Renamed")),
      },
      {
        label: p.is_folder ? "Delete folder…" : "Delete playlist…",
        hint: "⌫",
        action: () => void deleteItem(source, path, p, false),
      },
    );
    menu = { x: e.clientX, y: e.clientY, items };
  }

  /** The selected playlist's library and path, if OpenCrate can edit it. */
  function selectedItem(): { source: Source; path: string; p: PlaylistRow } | null {
    if (selectedPlaylist === null) return null;
    const source = sources.find((s) => s.id === selectedSource);
    if (!source || !editable(source)) return null;
    const find = (list: TreeNode[], prefix: string): { path: string; p: PlaylistRow } | null => {
      for (const n of list) {
        const path = join(prefix, n.playlist.name);
        if (n.playlist.id === selectedPlaylist) return { path, p: n.playlist };
        const inner = find(n.children, path);
        if (inner) return inner;
      }
      return null;
    };
    const hit = find(trees.get(source.id)?.nodes ?? [], "");
    return hit && { source, ...hit };
  }

  /** Delete a playlist or folder; asks first unless `now` (⌘/Ctrl-Delete). */
  async function deleteItem(source: Source, path: string, p: PlaylistRow, now: boolean) {
    if (!now) {
      const ok = await ask(
        p.is_folder
          ? `Delete the folder "${p.name}" and everything in it from ${source.name}? Your tracks stay in the collection. A backup is made first.`
          : `Delete the playlist "${p.name}" from ${source.name}? Its tracks stay in the collection. A backup is made first.`,
        { title: "Delete?", kind: "warning", okLabel: "Delete" },
      );
      if (!ok) return;
    }
    await save(source, [{ kind: "delete", path }], "Deleted");
  }

  // Delete / Backspace in the sidebar deletes the selected playlist (asks
  // first; with ⌘/Ctrl at once, as in Rekordbox).
  function onNavKey(e: KeyboardEvent) {
    if (nameBox || (e.key !== "Delete" && e.key !== "Backspace") || e.altKey) return;
    const item = selectedItem();
    if (!item) return;
    e.preventDefault();
    void deleteItem(item.source, item.path, item.p, e.metaKey || e.ctrlKey);
  }

  function sourceMenu(e: MouseEvent, source: Source) {
    if (isDevice(source)) return;
    e.preventDefault();
    const items = editable(source) ? createItems(e, source, "") : [];
    items.push({ label: "New smart playlist…", action: () => (smartEditor = { sourceId: source.id }) });
    menu = { x: e.clientX, y: e.clientY, items };
  }

  async function save(source: Source, edits: PathEdit[], what: string) {
    for (const e of edits) showNow(source, e);
    await savePlaylistEdits(source.id, edits, what);
  }

  // ---- Showing an edit at once (saved in the background) ----

  const splitPath = (path: string): [string, string] => {
    const i = path.lastIndexOf(" / ");
    return i < 0 ? ["", path] : [path.slice(0, i), path.slice(i + 3)];
  };
  /** The children of the folder at `folder` ("" = top level). */
  function listAt(nodes: TreeNode[], folder: string): TreeNode[] | null {
    let list = nodes;
    if (!folder) return list;
    for (const name of folder.split(" / ")) {
      const n = list.find((x) => x.playlist.is_folder && x.playlist.name === name);
      if (!n) return null;
      list = n.children;
    }
    return list;
  }
  /** Stand-in ids for playlists made here, until the library is read again. */
  let tempId = -1;

  function showNow(source: Source, edit: PathEdit) {
    const tree = trees.get(source.id);
    if (!tree) return;
    const nodes = $state.snapshot(tree.nodes) as TreeNode[];
    const [parent, name] = splitPath(edit.path);
    const list = listAt(nodes, parent);
    const at = list ? list.findIndex((n) => n.playlist.name === name) : -1;
    const below = (list: TreeNode[], after?: string) =>
      after === undefined ? -1 : list.findIndex((n) => n.playlist.name === splitPath(after)[1]);
    switch (edit.kind) {
      case "create": {
        if (!list) return;
        const node = {
          playlist: { id: tempId--, source_id: source.id, parent_id: null, name, is_folder: edit.folder, position: 0, track_count: 0 },
          children: [],
        };
        const i = below(list, edit.after);
        // Rekordbox puts a new one first, Engine DJ and OpenCrate last (as when saved).
        if (i >= 0) list.splice(i + 1, 0, node);
        else if (source.kind === "engine_dj" || source.kind === "opencrate") list.push(node);
        else list.unshift(node);
        break;
      }
      case "rename":
        if (at >= 0 && list) list[at].playlist.name = edit.name;
        break;
      case "delete":
        if (at >= 0 && list) list.splice(at, 1);
        break;
      case "move": {
        if (at < 0 || !list) return;
        const [node] = list.splice(at, 1);
        const into = listAt(nodes, edit.parent);
        if (!into) return;
        into.splice(below(into, edit.after) + 1, 0, node);
        break;
      }
      case "add_tracks":
      case "remove_tracks":
        if (at >= 0 && list) {
          const n = edit.locations.length * (edit.kind === "add_tracks" ? 1 : -1);
          list[at].playlist.track_count = Math.max(0, list[at].playlist.track_count + n);
        }
        break;
      default:
        return;
    }
    trees = new Map(trees).set(source.id, { importedAt: tree.importedAt, nodes });
  }

  // A save failed: show the libraries' playlists as they really are.
  $effect(() => {
    const reload = () => {
      for (const id of trees.keys()) {
        const source = sources.find((s) => s.id === id);
        if (source) void loadTree(source);
      }
    };
    window.addEventListener("krate:playlists-reload", reload);
    return () => window.removeEventListener("krate:playlists-reload", reload);
  });

  // "New playlist from selection" in the track list's menu: ask for a name
  // here, then create the playlist with those tracks in it.
  $effect(() => {
    const onNew = (ev: Event) => {
      const d = (ev as CustomEvent<{ sourceId: number; locations: string[]; x: number; y: number }>).detail;
      const source = sources.find((s) => s.id === d.sourceId);
      if (!source || !editable(source) || !d.locations.length) return;
      nameBox = {
        x: d.x,
        y: d.y,
        title: "New playlist",
        value: "",
        done: async (name) => {
          expanded = new Set(expanded).add(`s${source.id}`);
          await save(
            source,
            [
              { kind: "create", path: name, folder: false },
              { kind: "add_tracks", path: name, locations: d.locations },
            ],
            "New playlist",
          );
        },
      };
    };
    window.addEventListener("krate:new-playlist", onNew);
    return () => window.removeEventListener("krate:new-playlist", onNew);
  });

  // Other features can ask for a name in the same small box
  // (`krate:ask-name`; `done` gets the trimmed, non-empty name).
  $effect(() => {
    const onAsk = (ev: Event) => {
      const d = (ev as CustomEvent<{ x: number; y: number; title: string; value: string; done: (name: string) => void }>).detail;
      nameBox = { x: d.x, y: d.y, title: d.title, value: d.value, done: d.done };
    };
    window.addEventListener("krate:ask-name", onAsk);
    return () => window.removeEventListener("krate:ask-name", onAsk);
  });

  // ---- A DJ controller's library knob (`krate:browse`) ----

  // The highlighted row is marked on the element itself: rows come and go
  // with their folders, and this is only used with a controller.
  let nav: HTMLElement | undefined = $state();
  let cursor: HTMLElement | null = null;

  function browse(kind: string, steps: number) {
    if (!nav) return;
    const rows = [...nav.querySelectorAll<HTMLElement>(".item")];
    if (!rows.length) return;
    if (!cursor?.isConnected) cursor = null;
    const at = cursor ?? rows.find((r) => r.classList.contains("selected")) ?? null;
    if (kind === "move" || kind === "playlist") {
      const from = at ? rows.indexOf(at) : -1;
      mark(rows[Math.min(rows.length - 1, Math.max(0, from < 0 ? 0 : from + steps))]);
    } else if (at) {
      mark(at);
      const folder = at.querySelector<HTMLButtonElement>("button.label.folder");
      if (kind === "toggle") (folder ?? at.querySelector<HTMLButtonElement>("button.twisty"))?.click();
      else if (kind === "enter") {
        if (folder) folder.click();
        else {
          at.querySelector<HTMLButtonElement>("button.label")?.click();
          ui.browseFocus = "tracks";
        }
      }
    }
  }

  function mark(row: HTMLElement) {
    cursor?.classList.remove("cursor");
    cursor = row;
    row.classList.add("cursor");
    row.scrollIntoView({ block: "nearest" });
  }

  $effect(() => {
    const onBrowse = (ev: Event) => {
      const d = (ev as CustomEvent<{ kind: string; steps?: number }>).detail;
      if (d.kind === "playlist") ui.browseFocus = "playlists";
      if (d.kind === "playlist" || ui.browseFocus === "playlists") browse(d.kind, d.steps ?? 0);
    };
    window.addEventListener("krate:browse", onBrowse);
    return () => window.removeEventListener("krate:browse", onBrowse);
  });

  function dropTracks(locations: string[], source: Source, path: string) {
    dropOver = "";
    if (!locations.length) return;
    void save(source, [{ kind: "add_tracks", path, locations }], "Added to playlist");
  }

  const kindLabel = {
    rekordbox_xml: "Rekordbox XML",
    traktor_nml: "Traktor",
    rekordbox_db: "Rekordbox",
    engine_dj: "Engine DJ",
    rekordbox_usb: "Rekordbox OneLibrary",
    rekordbox_usb_legacy: "Rekordbox Device Library",
    engine_usb: "Engine DJ",
    opencrate: "OpenCrate",
  } as const;
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<nav data-oc-sidebar bind:this={nav} onkeydown={onNavKey} use:dragScroll>
  <div class="head">
    <h2>Libraries</h2>
    {#if oncollapse}
      <button class="collapse" onclick={oncollapse} title="Hide the sidebar" aria-label="Hide the sidebar">‹</button>
    {/if}
  </div>
  {#if libraries.length === 0}
    <p class="empty">Nothing imported yet.</p>
  {/if}
  {#each libraries as source (source.id)}
    {@render sourceRow(source)}
  {/each}
  {#if devices.length}
    <h2 class="devices">Devices</h2>
    {#each devices as d (d.root)}
      <div class="device" title={d.root}>
        <span class="device-name">{d.name}</span>
        {#if d.free_bytes !== null}<span class="meta">{size(d.free_bytes)} free</span>{/if}
        <button class="eject" title="Eject {d.name}" aria-label="Eject {d.name}" disabled={ejecting !== ""}
          onclick={() => eject(d)}>⏏</button>
      </div>
      {#each [byId(d.rekordbox), byId(d.rekordbox_legacy), byId(d.engine)] as source}
        {#if source}{@render sourceRow(source)}{/if}
      {/each}
      {#if d.error}<p class="empty small" title={d.error}>Couldn't read part of this stick</p>{/if}
      {#if !d.rekordbox && !d.rekordbox_legacy && !d.engine && !d.error}<p class="empty small">Reading…</p>{/if}
    {/each}
  {/if}
</nav>

{#snippet sourceRow(source: Source)}
    {@const key = `s${source.id}`}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="source"
      class:drop-above={libraryOver?.id === source.id && !libraryOver.below}
      class:drop-below={libraryOver?.id === source.id && libraryOver.below}
      use:dropZone={{
        accepts: (p) => p.kind === "library" && p.sourceId !== source.id && !isDevice(source),
        over: (_, at, node) => (libraryOver = { id: source.id, below: isBelow(at.y, node) }),
        leave: () => {
          if (libraryOver?.id === source.id) libraryOver = null;
        },
        drop: (p, at, node) => {
          if (p.kind === "library") order = moveLibrary(libraries, p.sourceId, source.id, isBelow(at.y, node)) ?? order;
        },
      }}
    >
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="item"
        data-oc-drop={source.kind === "opencrate" ? "" : undefined}
        class:selected={selectedSource === source.id && selectedPlaylist === null && selectedSmart === null}
        class:drop={dropOver === `${source.id}:`}
        oncontextmenu={(e) => sourceMenu(e, source)}
        use:dragSource={{
          // A stick's libraries stay under their device.
          payload: () => (isDevice(source) ? null : { kind: "library", sourceId: source.id, label: source.name }),
          ignore: ".twisty, .add, .remove",
        }}
        use:dropZone={{
          accepts: (p) => p.kind === "playlist" && p.sourceId === source.id,
          over: () => (dropOver = `${source.id}:`),
          leave: () => {
            if (dropOver === `${source.id}:`) dropOver = "";
          },
          drop: (p) => p.kind === "playlist" && dropPlaylist(p, source, "", "into", ""),
        }}
      >
        <button class="twisty" aria-label="Expand" onclick={() => toggle(key, source)}>
          {expanded.has(key) ? "▾" : "▸"}
        </button>
        <button class="label" onclick={() => onselect(source.id, null)} title={source.path}>
          {#if isDevice(source)}
            <span class="name">{kindLabel[source.kind]}</span>
            <span class="meta">{source.track_count.toLocaleString()} tracks · read-only</span>
          {:else}
            <span class="name">{source.name}</span>
            <span class="meta">{kindLabel[source.kind]} · {source.track_count.toLocaleString()}</span>
          {/if}
        </button>
        {#each sourceMarks() as Mark}<Mark {source} />{/each}
        {#if editable(source)}
          <button
            class="add"
            title={source.kind === "opencrate" ? "New playlist or folder, add music" : "New playlist or folder"}
            aria-label="New playlist or folder"
            onclick={(e) => {
              menu = { x: e.clientX, y: e.clientY, items: createItems(e, source, "") };
            }}>+</button
          >
        {/if}
        {#if !isDevice(source)}
          <button class="remove" title="Remove from OpenCrate (your DJ library is not touched)" onclick={() => onremove(source)}>
            ×
          </button>
        {/if}
      </div>
      {#if expanded.has(key)}
        {@render nodes(trees.get(source.id)?.nodes ?? [], source, 1, "")}
        {#each smarts.get(source.id) ?? [] as sp (sp.id)}
          <!-- Not a drop target: tracks can't be dragged into rules. -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="item smart" class:selected={selectedSmart === sp.id} style:padding-left="14px" oncontextmenu={(e) => smartMenu(e, sp)}>
            <span class="twisty count" title="{sp.count.toLocaleString()} songs match">{sp.count}</span>
            <button class="label" onclick={() => onselectsmart?.(source.id, sp.id)} title="{sp.name} (smart playlist, {sp.count.toLocaleString()} songs)">
              <span class="name">{sp.name} <span class="smart-mark" aria-hidden="true">⚙</span></span>
            </button>
          </div>
        {/each}
      {/if}
    </div>
  {/snippet}

{#snippet nodes(list: TreeNode[], source: Source, depth: number, prefix: string)}
  {#each list as node, i (node.playlist.id)}
    {@const p = node.playlist}
    {@const path = join(prefix, p.name)}
    <!-- Folders are remembered by path: ids change when a library is re-read. -->
    {@const key = folderKey(source, path)}
    {@const dropKey = `${source.id}:${path}`}
    {@const sourceId = source.id}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="item"
      data-oc-drop={source.kind === "opencrate" && !p.is_folder ? path : undefined}
      class:selected={selectedPlaylist === p.id}
      class:drop={dropOver === dropKey && (drag.payload?.kind !== "playlist" || dropWhere === "into")}
      class:drop-above={dropOver === dropKey && drag.payload?.kind === "playlist" && dropWhere === "above"}
      class:drop-below={dropOver === dropKey && drag.payload?.kind === "playlist" && dropWhere === "below"}
      style:padding-left="{depth * 14}px"
      oncontextmenu={(e) => nodeMenu(e, source, path, p)}
      use:dragSource={{
        payload: () => (editable(source) ? { kind: "playlist", sourceId: source.id, path, label: p.name } : null),
        end: () => (dropOver = ""),
        ignore: "input",
      }}
      use:dropZone={{
        accepts: (d) =>
          d.kind === "playlist"
            ? canMoveTo(d, source, path)
            : d.kind === "tracks" && !p.is_folder && editable(source),
        over: (d, at, node) => {
          dropOver = dropKey;
          if (d.kind === "playlist") dropWhere = whereOn(at.y, node, p.is_folder, expanded.has(key));
        },
        leave: () => {
          if (dropOver === dropKey) dropOver = "";
        },
        drop: (d, at, node) => {
          if (d.kind === "playlist") {
            const prev = i > 0 ? join(prefix, list[i - 1].playlist.name) : "";
            dropPlaylist(d, source, path, whereOn(at.y, node, p.is_folder, expanded.has(key)), prev);
          } else if (d.kind === "tracks") dropTracks(d.locations, source, path);
        },
      }}
    >
      {#if p.is_folder}
        <button class="twisty" aria-label="Expand" onclick={() => toggle(key)}>
          {expanded.has(key) ? "▾" : "▸"}
        </button>
        <button class="label folder" onclick={() => toggle(key)}>
          <span class="name">{p.name}</span>
        </button>
      {:else}
        <!-- The song count sits where folders have their arrow. -->
        <span class="twisty count" title="{p.track_count} tracks">{p.track_count}</span>
        <button class="label" onclick={() => onselect(sourceId, p.id)} title={p.name}>
          <span class="name">{p.name}</span>
        </button>
      {/if}
      {#if editable(source)}
        <button
          class="add"
          title={p.is_folder
            ? "New playlist or folder in this folder"
            : source.kind === "opencrate"
              ? "Add music to this playlist, or make a new playlist or folder"
              : "New playlist or folder below this one"}
          aria-label="New playlist or folder"
          onclick={(e) => {
            const [parent] = p.is_folder ? [path] : [prefix];
            const items = createItems(e, source, parent, p.is_folder ? undefined : path);
            // On one of OpenCrate's own playlists: adding music into it comes first.
            if (source.kind === "opencrate" && !p.is_folder) items.unshift(...addHereItems(path));
            menu = { x: e.clientX, y: e.clientY, items };
          }}>+</button
        >
      {/if}
    </div>
    {#if p.is_folder && expanded.has(key)}
      {@render nodes(node.children, source, depth + 1, path)}
    {/if}
  {/each}
{/snippet}

{#if smartEditor}
  <SmartEditor sourceId={smartEditor.sourceId} existing={smartEditor.existing} onclose={() => (smartEditor = null)} onsaved={smartSaved} />
{/if}
{#if menu}<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />{/if}
{#if nameBox}
  {@const box = nameBox}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="name-backdrop" onmousedown={() => (nameBox = null)}></div>
  <div class="name-box" role="dialog" aria-label={box.title}>
    <span class="title">{box.title}</span>
    <!-- svelte-ignore a11y_autofocus -->
    <input
      autofocus
      bind:value={box.value}
      onkeydown={(e) => {
        if (e.key === "Escape") nameBox = null;
        if (e.key === "Enter") {
          // Take what's needed before closing: `box` follows `nameBox`.
          const { done, value } = box;
          const name = value.trim();
          nameBox = null;
          if (name && !name.includes(" / ")) done(name);
        }
      }}
      onblur={() => (nameBox = null)}
    />
  </div>
{/if}

<style>
  /* Shown when hovering the row. */
  .add {
    visibility: hidden;
    color: var(--muted);
    font-size: 15px;
    line-height: 1;
    padding: 0 4px;
    border-radius: 4px;
  }
  .item:hover .add {
    visibility: visible;
  }
  .add:hover {
    color: var(--text);
    background: var(--hover);
  }
  .item.drop {
    outline: 1px solid var(--accent);
    background: var(--accent-bg);
  }
  .item.drop-above {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .item.drop-below {
    box-shadow: inset 0 -2px 0 var(--accent);
  }
  .source.drop-above {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .source.drop-below {
    box-shadow: inset 0 -2px 0 var(--accent);
  }
  .name-box {
    position: fixed;
    z-index: 61;
    left: 50%;
    top: 40%;
    transform: translate(-50%, -50%);
    width: min(420px, 90vw);
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 18px 20px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    box-shadow: var(--shadow);
  }
  .name-backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: rgba(0, 0, 0, 0.45);
  }
  .name-box .title {
    font-size: 15px;
    font-weight: 600;
    color: var(--text);
  }
  .name-box input {
    font-size: 14px;
    padding: 8px 10px;
  }
  nav {
    overflow-y: auto;
    padding: 8px 0;
    font-size: 13px;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-right: 6px;
  }
  .collapse {
    border: none;
    background: none;
    color: var(--muted);
    font-size: 15px;
    line-height: 1;
    padding: 0 6px 2px;
    border-radius: 4px;
    cursor: pointer;
  }
  .collapse:hover {
    color: var(--text);
    background: var(--hover);
  }

  h2 {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    margin: 4px 12px 8px;
  }
  .empty {
    color: var(--muted);
    margin: 0 12px;
  }
  .small {
    font-size: 11px;
    margin: 2px 12px 4px 30px;
  }
  h2.devices {
    margin-top: 16px;
  }
  .device {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 2px 6px 0;
    padding: 2px 6px 2px 8px;
  }
  .device-name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .eject {
    margin-left: auto;
    color: var(--muted);
    font-size: 14px;
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--border);
  }
  .eject:hover:not(:disabled) {
    color: var(--text);
    background: var(--hover);
  }
  .item {
    display: flex;
    align-items: center;
    padding-right: 6px;
    border-radius: 4px;
    margin: 0 6px;
  }
  .item:hover {
    background: var(--hover);
  }
  .item.selected {
    background: var(--accent-bg);
  }
  .item:global(.cursor) {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  button {
    background: none;
    border: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    padding: 0;
  }
  .twisty {
    width: 18px;
    flex: none;
    color: var(--muted);
    text-align: center;
  }
  .label {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    padding: 4px 2px;
    text-align: left;
  }
  .item:not(.source > .item) .label {
    flex-direction: row;
  }
  /* Playlist rows: room for a song count in the arrow's slot. */
  .item:not(.source > .item) .twisty {
    width: 30px;
  }
  .twisty.count {
    text-align: right;
    padding-right: 6px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }
  .smart-mark {
    opacity: 0.5;
    font-size: 0.85em;
    margin-left: 2px;
  }
  .folder .name {
    color: var(--muted);
  }
  .meta,
  .count {
    font-size: 11px;
    color: var(--muted);
    flex: none;
  }
  .remove {
    visibility: hidden;
    color: var(--muted);
    font-size: 15px;
    padding: 0 4px;
  }
  .item:hover .remove {
    visibility: visible;
  }
</style>
