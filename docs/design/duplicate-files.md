# Design: removing duplicate files

Status: **approved 2026-11-19** (OS Trash, cues/rating carried over, default keeper rule, steps 1-2 first, exact copies only). Steps 1 (find), 2 (OpenCrate's library + Trash) and 3 (Engine DJ writer, `convert::engine_remove`, with Undo for the libraries) are built; 4a (Rekordbox playlist places + rating via the existing playlist writer, `convert::rekordbox_remove`) is built. 4b (taking the extra track out of Rekordbox's collection) is written and tested on a copy but switched off (`COLLECTION_REMOVAL_VERIFIED = false`) until it's compared with a real Rekordbox "Remove from Collection" before/after; also still to do for 4b: carrying Rekordbox cues to the kept track, ANLZ files. Note: Engine's `PlaylistEntity` has no foreign key to `Track`, so the writer removes those rows itself; playlist places move by changing the entry's `trackId` in place (keeps the chain). This one
deletes things from a DJ's real libraries and music folder, so it follows the
two-way-sync way of working: design, approval, then small steps.

## The problem (found 2026-11-19)

The developer's music folder holds byte-for-byte identical pairs such as
`1-02 Airacobra.aiff` and `1-02 Airacobra-1.aiff` (same SHA-1), and both are
separate tracks in Rekordbox and Engine DJ (about 67 pairs in each, 76 in
OpenCrate's own library). They have different "added" dates, so a DJ app
imported them at different times. Today OpenCrate can:

- *report* duplicates (Tidy → Health, read-only);
- *merge* duplicate songs inside OpenCrate's own library (keeps every version
  of the DJ data, never touches files or the DJ apps).

It cannot remove the extra entry from Rekordbox or Engine DJ, or the extra
file. That is this feature.

## What we want

1. Find **exact** duplicate files (identical bytes) reliably.
2. Per group pick the copy to keep, with a good default, and show exactly what
   will happen before anything changes.
3. Remove the extra copies from **every library that has them** (Rekordbox,
   Engine DJ, OpenCrate's own) without losing playlist membership, cues or
   ratings the extra entry carried.
4. Move the extra files to the **Trash** (never delete), only after the
   libraries are updated and verified.
5. Everything backed up, one undo for the libraries.

Not in scope: songs that are the *same recording in a different file* (a
re-encode, a different format, a different master). Those stay with
**Merge duplicate songs** and are never touched here. USB sticks (they're
exported copies: fix the source, re-export) and Rekordbox XML.

## Design

### 1. Finding (read-only, stoppable)

New part of Tidy → **Health** ("Duplicate files"), same flow as the other
tools: one main button ("Find duplicates"), a list to review, one
`primary big` apply button, then Undo.

- Candidates: tracks (any library on this computer) whose files have the same
  size. Then a SHA-256 of the whole file, streamed (no memory spike), in the
  status bar with a working ✕ (`trackRead`; hashing is read-only). Hashes of
  unchanged files (path + size + mtime) are cached in OpenCrate's database, so
  the second scan is fast.
- A group = files with the same hash. Missing files and the DJ apps' `._`
  files are ignored.
- The list shows each group: the files (path, size, which libraries hold them,
  playlists / cues / rating each carries), with the proposed keeper marked.

### 2. Which copy is kept (default, changeable per group)

In order: (1) a name without a copy suffix (`-1`, ` (1)`, ` copy`) beats one
with it; (2) the copy that carries more DJ data (playlists, then cues/loops,
then rating); (3) the earliest added; (4) shorter path. A setting remembers
"prefer Rekordbox's / Engine's / OpenCrate's" only if wanted later. The user
can click another copy in a group to change it, or untick a group.

### 3. What happens to the extra copy, per library

For each library that has an entry for the extra file:

1. **Playlists:** the keeper's entry is added to every playlist that held the
   extra entry and doesn't hold the keeper (position: where the extra was).
   Nothing is removed from a playlist before this is in place.
2. **Cues, loops, grid, rating, tags:** *fill gaps only*, as in Merge sync
   (the keeper's own data is never overwritten; the extra entry's cues go into
   free slots, its rating is used only if the keeper has none). The preview
   lists what moves over.
3. The extra **entry is removed** from that library.
4. If a library holds the extra file but **not** the keeper (e.g. only
   Engine has the `-1` copy), the entry is *re-pointed* to the keeper file
   (same relink machinery as Convert / Moved files, tags follow) instead of
   being removed, because there is nothing to merge it into.

Both files are identical, so "keeper" is only about which path and which
library entry survive.

### 4. The file

After every library step succeeded and was verified, the extra file goes to
the **Trash** (macOS: NSFileManager `trashItem` via the `trash` crate, Windows:
the Recycle Bin). If any library step failed or the DJ app was open, no file
is touched. Never `rm`, never a permanent delete.

### 5. Safety (same rules as every writer)

- Backup of each library first (`backup`, verified; proof value required by
  the writers, so skipping it is a compile error); refuse if Rekordbox /
  Engine DJ is running; one transaction per library; `PRAGMA integrity_check`
  after; read-back checks the entry is gone and the playlists hold the keeper.
- A run record (`duplicate-sets/<run>/`): the plan, the backups and the list
  of trashed files. **Undo** restores the libraries from those backups; the
  files come back with Finder's / Explorer's "Put Back" (OpenCrate lists their
  names and where they were so nothing has to be guessed). Undo is refused if
  a library changed since (as in Convert's undo), with the reason shown.
- Hashing is the only slow step; apply is one library write per app, so a ✕
  is offered only before apply starts.

### 6. Writers that don't exist yet (the real work)

- **Engine DJ:** remove a track. `Track` rows cascade to their playlist
  entries, performance data and so on (`ON DELETE CASCADE` in the schema), so
  this is the smaller one. Must also keep Engine's change-log / `lastEditTime`
  conventions as the other Engine writers do.
- **Rekordbox `master.db`:** remove a track (`djmdContent`). rbox has no
  delete for content, and a track is referenced from many tables:
  `djmdCue`, `djmdSongPlaylist`, `djmdSongHistory`, `djmdSongMyTag`,
  `djmdSongTagList`, `djmdSongRelatedTracks`, `djmdSongSampler`,
  `djmdSongHotCueBanklist`, `djmdActiveCensor`, `contentFile`, and its ANLZ
  analysis files on disk. It must mimic Rekordbox's own "Remove from
  Collection": diff `master.db` before and after doing that in Rekordbox on a
  test library (as was done for tag edits), including the `rb_local_usn` /
  `agentRegistry.localUpdateCount` bookkeeping. This is the riskiest part and
  gets verified against a copy of a real library (`KRATE_MASTER_DB`,
  `tests/rekordbox_write_fixtures.rs`) before it is ever pointed at a live one.
  ANLZ files: left in place first (harmless orphans), cleaned later only if
  Rekordbox's own behaviour shows it does.
- **OpenCrate's own library:** the existing merge, extended to the file step.

## Steps (each its own branch and its own go)

1. **Find** (Health → Duplicate files): hashing with cache, groups, default
   keeper, read-only list. No writes. Manual + changelog.
2. **OpenCrate library only:** merge the groups there (existing machinery)
   and Trash the extra files that no Rekordbox / Engine entry points at.
   Useful on its own for people who only use OpenCrate.
3. **Engine DJ remove-track writer** + playlist carry-over + preview + undo,
   tested on a copy of a real library.
4. **Rekordbox remove-track writer**, with the before/after diff work
   against Rekordbox itself, then the same flow.
5. Both apps in one run, with the Trash step after all libraries.

## Questions for the developer

1. **Trash vs. a holding folder.** I recommend the OS Trash (no doubling of
   disk space for ~6 GB of AIFFs; Put Back works). The alternative is a folder
   in OpenCrate's data folder that OpenCrate can restore from itself, at the
   cost of disk space and a cross-volume copy. OK with the Trash? (It adds the
   `trash` crate; I'd check the size impact, probably small.)
2. **Fill-gaps carry-over** of cues/rating from the extra entry into the
   keeper: yes, as above? Or just move playlists and drop the rest (simpler,
   but a rating or a cue on the "wrong" copy would be lost)?
3. **Default keeper:** is "no `-1` suffix first, then most DJ data, then
   earliest" right for your library? In the Airacobra case the original
   (`...Airacobra.aiff`, added 2025-07-06) is the *later* added of the two.
4. **Order of work:** steps 1 then 2 (safe, no DJ-app writes) first, and
   decide on the Engine / Rekordbox writers after you've seen the list? I
   recommend this: step 1 is also what tells us how many pairs are exact
   copies and how many are different versions.
5. **Scope guard:** only exact (hash-identical) copies are ever offered for
   removal. Same song in another format or a different mix is never touched
   here. Agreed?
