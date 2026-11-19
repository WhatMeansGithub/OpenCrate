# Design: custom tags and smart playlists

Status: **approved 2026-11-19; steps 1 and 2 built** (see "As built") (ROADMAP M4). Direction agreed in
chat 2026-11-19: tags live in OpenCrate's own database first, one tag set
across all libraries; mirroring into Rekordbox My Tags comes after.

## What we want

1. Put your own tags on songs ("peak time", "warm-up", "vocal", "sad") and
   find them again, whichever DJ app the song came from.
2. **Smart playlists**: a saved set of rules (tag, BPM range, key, rating,
   genre, date added, comment…) that always shows what matches *now*.
3. Tags and smart playlists reach Rekordbox (My Tags) when the user wants.
4. Safety as everywhere: tags are OpenCrate's own data. Writing them
   anywhere else goes through `backup` + `convert`, with a preview.

Not in scope now: tag colours/icons beyond a plain colour, tags on Engine
(it has no equivalent, see below), cloud sync of tags.

## What exists

- Rekordbox `master.db`: `djmdMyTag` (name, `seq`, `attribute` 0 = tag /
  1 = group, `parent_id` or `'root'`) and `djmdSongMyTag` (song ↔ tag).
  rbox has the models. Smart playlists are `djmdPlaylist.SmartList`
  (rules evaluated by `vendor/rbox/src/masterdb/smart_list.rs`). Today the
  reader flattens a smart playlist into a normal one; we write neither.
- Engine DJ: a `Smartlist` table (uuid, title, parent path, `rules` text)
  but **no My Tags**. Tags can't be mirrored there; at most the tag names
  could go into the comment field (opt-in, see Questions).
- OpenCrate's DB (`library/migrations.rs`): the right home for our tags.

## Model

New tables (migration):

- `tags (id, name, group_id NULL, position, colour NULL)`; groups are tags
  with `is_group = 1`, one level deep, like Rekordbox. Names unique per
  group, case-insensitive.
- `track_tags (track_id, tag_id)`.
- `smart_playlists (id, name, parent folder, position, rules_json, match_all)`.

**Tags belong to songs, not to a library's copy.** A song OpenCrate has
under several sources (Rekordbox, Engine, stick) carries one tag set
through the song/link tables that two-way sync already uses
(`linked_tracks`); tags join through that link, not through a source row.
A track that is in only one library is simply a one-source song.

## Smart playlist rules

Rules are JSON: `{ match: "all" | "any", rules: [ {field, op, value} ] }`,
one level of nesting (a group of rules inside the list) at most.

| Field | Operators |
|---|---|
| tag | has / doesn't have / has any of / has all of |
| title, artist, album, genre, label, comment | contains, is, starts with, is empty |
| BPM | between, ≥, ≤ |
| key | is, is compatible with (Camelot neighbours) |
| rating | ≥, ≤, is |
| year, date added, last played | before / after / in the last N days |
| in playlist | is in / isn't in |

- **Evaluated live** in SQL from the rules (bound parameters, never text
  pasted into SQL), so a smart playlist is never a stale copy. It appears
  in the sidebar as its own playlist type and can't be edited by dragging
  tracks into it.
- A "Make a normal playlist from this" action freezes the current result.
- Rekordbox's own smart lists we already read stay normal playlists in the
  sidebar for now; **import of their rules** into ours is a later step.

## Writing out (step 3, after the in-app part works)

- **Rekordbox My Tags**: writer in `convert::rekordbox_db` in the same
  style as the playlist writer (only changed rows, new rows with Rekordbox's
  own id/uuid/usn bookkeeping, `rb_local_usn` from `agentRegistry`, backup,
  app-closed check, integrity check). Direction: OpenCrate → Rekordbox by
  default; reading Rekordbox's My Tags *in* is a one-time, by-hand import
  that only adds.
- **Rekordbox smart list**: the same rules written as `SmartList` XML,
  when every rule maps to something Rekordbox understands (the editor
  says which don't).
- **Engine**: nothing to write for tags. Smart playlists could be written
  to `Smartlist`; rule format to be checked on a real library first.

## Two-way sync

Tags become a new field group next to Tags, Rating, Cues, Loops, Grid
(`sync::merge`, baselines, `REVERSIBLE`). Only libraries that can hold
tags take part (Rekordbox). Conflicts follow the group's rule from
Settings; "Combine" (union of tags, removals asked) is the default here.

## UI

- **Tag column** in the track list (chips, hidden at first like Comment);
  tags are searchable in the search box as `#tag`.
- **Right-click → Tags ▸** lists tags with check marks for the selection
  (mixed state for several songs), plus "New tag…" (the existing centred
  name dialog).
- **Edit info dialog** gets a Tags row (chips + add).
- **Sidebar**: a "Tags" section (a tag with a count shows the songs that
  have it; rename/merge/delete from its menu) and smart playlists in the
  playlist tree with their own icon.
- **Rule editor**: a dialog opened by "New smart playlist…" / "Edit rules…",
  rows of field / operator / value with a live match count.
- Shared button classes only, `.subnav` for parts of a screen, nothing
  long-running without a status-bar ✕.

## Steps

1. Branch `custom-tags`: migration, tag CRUD in `krate-core`, tag column,
   track menu, edit dialog row, `#tag` search. Manual + changelog.
2. Smart playlists: rules model + SQL builder (unit tests per field),
   evaluation, sidebar, rule editor.
3. Rekordbox My Tags writer and one-time import (against a copy,
   `KRATE_MASTER_DB`).
4. Two-way sync group for tags; Rekordbox smart list write-out.

Each step is its own branch and its own go.

## Questions

1. Tag names into the comment field for Engine/files (so players without
   tags still see them)? I'd say no: it mangles the comment. Opt-in setting
   later, if wanted.
2. Do tags also go into the audio file's tags (e.g. a `GROUPING`/custom
   frame) so they survive outside OpenCrate? Safe via the tag writer, but
   other apps ignore them. I'd skip it for now.
3. Case: "Warm-up" and "warm up" merge or stay separate? Proposal: names
   are case-insensitive unique; no other normalisation.

## As built (2026-11-19)

- Tags are flat (no groups, colours or order yet) and keyed by the song's
  file (`track_tags.path_key`, NFC, lower case), not by `linked_tracks`, so a
  library being re-read never loses them. `Library::move_tags` re-keys them when
  OpenCrate converts, relinks or restores a file.
- Search words starting with `#` match tags (spaces in a name written `-`).
- Smart playlists belong to one library (`smart_playlists.source_id`), rules are
  one flat list matched with all/any (no nesting), evaluated in SQL by
  `library/smart.rs`. Fields: title, artist, album, genre, label, comment, tag,
  BPM, rating, year, key (also "compatible"), date added, in playlist. Last played
  is not stored by OpenCrate, so it isn't offered.
- Not built: "make a normal playlist from this" (use New playlist from selection),
  tag groups/colours, sidebar Tags section, Rekordbox My Tags / smart list write-out,
  Engine Smartlist, two-way sync of tags (steps 3 and 4).
- Questions answered: no tag names into comments, no tags in audio files, tag
  names are case-insensitive unique.
