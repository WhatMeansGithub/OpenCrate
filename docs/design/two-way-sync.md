# Design: two-way and automatic sync

Status: **approved 2026-10-20**, with the answers in "Decisions" at the
end (ROADMAP M4 "Two-way sync groundwork", M6b "Automatic sync").

## What we want

1. A change made in **any** library (Rekordbox, Engine DJ, an Engine
   stick, later others) or **in OpenCrate** reaches the others.
2. A change is never mistaken for a deletion, and a conflict is never
   settled silently.
3. Every sync run can be undone as one.
4. Later, opt-in: OpenCrate writes changes **automatically**, with no Sync
   button, still with all of the above.

Not in scope: deleting tracks from a library because they were deleted
in another (stays an explicit Rewrite choice, as today); cloud sync (M10).

## Today, and what's missing

- OpenCrate imports each library separately: `tracks` rows belong to one
  `source`. Nothing says "Rekordbox track 812 and Engine track 77 are the
  same song", except that sync matches them by path at write time.
- Sync is one-shot: parse source → plan → write target. It has no memory,
  so it can't tell "Engine deleted this cue" from "Rekordbox added it", or
  which side changed since last time.
- OpenCrate's own edits (`track_edits`: cues, loops, grids, by file path) are
  saved by hand to one library at a time.

Two-way sync needs three things the code doesn't have: **identity** (which
tracks and playlists are the same), **memory** (what each library held
after the last sync) and **rules** (what to do when two sides changed).

## The model: OpenCrate is the hub

Libraries don't sync with each other pairwise. Each library syncs with
OpenCrate, and OpenCrate holds the agreed version of every linked track and
playlist. With three libraries that's three links instead of six pairs, and
a fourth app adds one more link, not three.

For every linked track OpenCrate keeps:

- the **agreed state**: the full version, per field group (below). It can
  hold more than any one app (memory cues, any colour), so nothing is lost
  when an app can't store something (principle 4);
- per library, a **baseline**: exactly what that library held for the
  track right after the last successful sync, in that library's own terms
  (after any translation down, e.g. memory cues dropped for Engine).

A sync run then works the same for every library:

1. **Read** each library (the parsers, as today).
2. **Detect** its changes: current value ≠ baseline. Because the baseline
   is what was actually written, a translated-down value (Engine without
   the memory cues) matches its baseline and isn't seen as a change.
3. **Merge** changes into the agreed state, field group by field group:
   - nobody changed it → nothing to do;
   - one side changed it (a library or OpenCrate) → that becomes the agreed
     value; a library change is laid over the agreed state, so the parts
     that library can't hold are kept (Engine's new hot cues + OpenCrate's
     memory cues);
   - several sides changed it to the **same** value → fine;
   - several sides changed it **differently** → a **conflict**, settled by
     the rule for that group (below) or by the user in the preview.
4. **Plan** each library's writes: wherever its baseline ≠ the agreed
   state translated for it.
5. **Preview**, then **write** through `backup` + `convert` as today
   (backup first, app closed, transaction, integrity check, read-back).
6. **Record** the new baselines from the read-back, only for what was
   actually written.

### Field groups

Changes and conflicts are handled per group, not per track, so a rating
changed in Rekordbox and cues changed in Engine on the same track both go
through without a conflict.

| Group | Contents |
|---|---|
| tags | title, artist, album, genre, label, remixer, comment, year, key |
| rating | star rating |
| colour | track colour (when M4 adds it) |
| cues | hot and memory cues, with names and colours |
| loops | saved loops |
| grid | beatgrid |
| playlist | a playlist's name, folder and its tracks in order |

Play counts and history are read but not synced (they belong to each
app; M7 shows them combined).

### Pending changes are worked out, not queued

There's no separate queue of changes to write. A library is out of date
wherever its baseline differs from the agreed state. Editing in OpenCrate
updates the agreed state; the next sync (or the automatic writer) writes
whatever differs. A crash, a closed laptop or an app left open loses
nothing: the difference is still there next time. The UI can always show
"3 changes waiting for Engine DJ (Engine is open)".

## Identity: which tracks and playlists are the same

New table `linked_tracks` (one row per song as OpenCrate knows it), and
`track_links` joining it to each library's own track ID. Matching, in
order:

1. **Path**: the same file (`apps::same_path`, NFC/NFD-safe, with the MP3
   offset rule applied to cues as today).
2. **Moved file**: same file size + duration (±1 s) + artist and title.
3. **Audio fingerprint**, once M7's module is installed.

Steps 2 and 3 are shown in the preview as "probably the same track" and
are linked only when the user confirms. A link, once made, survives
renames and moves (that's the point of storing it). Files converted in M5
keep their link.

Playlists link by their path ("Folder / Name") the first time, then by the
link, so renaming a playlist in one app renames it in the others instead
of creating a copy.

## Conflict rules

Per field group, chosen in Settings (each group can use a different
rule):

- **Ask me** (default): the preview lists the conflict with both values;
  nothing in conflict is written until the user picks.
- **From library X** always wins.
- **Newest change** wins, by the app's own edit time where it has one
  (Rekordbox `updated_at`, Engine `lastEditTime`), else when OpenCrate saw it.
- **Combine** (cues, loops, playlists only): keep both sides' additions;
  a removal on one side and an edit on the other is still asked.

Removals (a cue, loop or playlist entry removed on one side):

- **Automatic sync on:** a removal is a change like any other (it differs
  from the baseline), so it reaches the other libraries.
- **Otherwise (default), and in manual syncs:** removals aren't passed on,
  like today's Merge. The preview says "removed in Engine DJ, kept in the
  others", the agreed state keeps the item, and it isn't put back into
  the library that removed it (that library's baseline records the
  removal).

A **track** removed from one library is never removed from the others;
the preview says "no longer in Rekordbox" and the link is kept.

## Undo a whole sync

Each run gets an ID in a new `sync_runs` table. Every backup made in the
run carries it (a field in the backup manifest). Backups shows the run as
one entry; **Undo this sync** restores all its backups (each app must be
closed, as for any restore) and puts the baselines and agreed state back
as they were before the run (saved in the run's row as a compact
snapshot of what changed).

## Automatic sync (opt-in, later)

Built on the above with **no write path of its own**: it runs the same
sync, triggered by events instead of the Sync button.

- **Profiles** (M6b): which libraries take part, scope per library
  (everything / chosen playlists), rules.
- **Triggers:**
  - an edit in OpenCrate (cue, grid, rating, Tidy, playlist): wait until
    edits stop for a few seconds, then write in one batch;
  - a DJ app closing (`apps::running()` open → closed): read it, then
    write its changes to the others;
  - OpenCrate starting: compare library fingerprints (cheap); if any changed,
    sync in the background after the first screen.
- **Libraries whose app is open wait** until it closes; a stick only when
  plugged in. The status bar shows what's waiting.
- **Backups:** one per library per OpenCrate session, made only when changes
  were detected, right before the first automatic write to that library
  in the session; later writes in the same session rely on it when
  nothing else wrote to the library since (otherwise a new backup). So a day of edits makes one
  restorable backup per library, not hundreds. Backups older than the
  retention setting (e.g. 30 days, always keeping the last 10) are pruned.
- **Stops and asks** on anything not clean: a conflict, an unsure track
  match, a lossy translation the user hasn't accepted once, or more than a
  set number of changes at once (e.g. 200, in case something's wrong).
  Clean changes in other groups still go through.
- **Always visible:** a small "synced 2 min ago · 3 waiting" indicator,
  and every automatic run is in Backups as one undoable entry.

## Where the code goes

```
crates/krate-core/src/sync/      new: the sync engine (no tauri)
  mod.rs        run(): read → detect → merge → plan; SyncRun
  identity.rs   linking tracks and playlists
  state.rs      agreed state + baselines (OpenCrate's DB)
  merge.rs      per-group change detection and merging, conflict rules
convert/        unchanged role: writers per app, given a plan
src-tauri/src/features/sync.rs   existing; gains the two-way commands
src-tauri/src/features/autosync.rs, src/lib/features/autosync/   M6b
```

New tables (one migration): `linked_tracks`, `track_links`,
`linked_playlists`, `playlist_links`, `agreed_state` (linked item, group,
JSON value, changed_at, changed_by), `baselines` (library, linked item,
group, JSON value), `sync_runs`. `track_edits` becomes the "OpenCrate" part of
`agreed_state` and is migrated into it.

## Building it in steps

Each step is a branch, tested on copies in `test-libraries/`, and useful
on its own:

1. **Identity + memory.** Tables, linking, and today's one-way sync
   records baselines. No visible change except "probably the same track"
   in the preview. Tests: matching by path, moved files, NFC/NFD.
2. **Change detection and merging** for Rekordbox → Engine and OpenCrate's
   own edits, with conflicts in the preview. Tests: change on one side,
   both sides, removal, lossy target, never-synced track.
3. **Undo a whole sync.**
4. **Engine DJ → Rekordbox**: Rekordbox playlist writing is new (tags,
   cues, loops and grids are already written by Tidy and the edit saver).
5. **Star ratings and playlist editing in OpenCrate**, as edits to the agreed
   state (so they sync like any other change).
6. **Automatic sync** (M6b), after beta starts.

## Decisions (2026-10-20)

1. **Conflict rules:** a setting per field group: "Ask me" (default),
   "Newest change", "From library X" or "Combine" (cues, loops,
   playlists).
2. **Removals** are passed on only when automatic sync is enabled (off by
   default); manual syncs keep today's Merge behaviour (see Conflict
   rules).
3. **Step 2 scope:** tags, rating, cues, loops and grid; playlists come in
   step 4 with Engine DJ → Rekordbox.
4. **Automatic backups:** only when changes are detected, before the
   first write to that library in the session.
