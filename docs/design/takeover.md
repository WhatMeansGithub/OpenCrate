# Design: OpenCrate as master (the takeover)

Status: **draft, for the developer's approval** (2026-10-27). ROADMAP M3b
"OpenCrate as master, kept in step with Rekordbox"; builds on
`two-way-sync.md` ("OpenCrate is the hub").

## What it is

An opt-in switch: Settings → Library → **Use OpenCrate as my main library**.
Turning it on runs the takeover once. Afterwards OpenCrate's own library is
the hub, and the computer's Rekordbox is kept in step with it in both
directions. Off (the default) = OpenCrate stays a sync manager, as today.

## The takeover writes nothing outside OpenCrate

It only reads Rekordbox and only writes OpenCrate's own database, so it
can't damage Rekordbox, and it can be undone by turning the switch off
(the songs and playlists stay in OpenCrate's library).

## What it does, in order

1. **Checks** Rekordbox's library opens and reads (Rekordbox may stay open:
   nothing is written to it).
2. **Imports the whole library** into OpenCrate's own library, as the
   0.1.20 import does (songs where their files are, every playlist, every
   version of cues / loops / grid / info). Songs already in OpenCrate are
   matched by content, not added twice.
3. **Remembers Rekordbox's identity** (new, migration):
   - the library's id (`djmdProperty.DBID`), so sticks stay Rekordbox's;
   - each song's Rekordbox track id, as a link from the OpenCrate song
     (`track_links` with the Rekordbox library), so later changes on
     either side reach the right song;
   - a **baseline**: what Rekordbox held for each song and playlist at the
     takeover. The first "keep in step" compares against it, so nothing in
     Rekordbox is mistaken for new or deleted.
4. **Copies Rekordbox's analysis files** (waveforms, grids, cues in
   `share/PIONEER/USBANLZ`) of those songs into OpenCrate's data folder,
   optional, on by default, size shown first. Today OpenCrate reads them
   from Rekordbox's folder; with the copy, sticks and waveforms still work
   if Rekordbox is ever removed.
5. **Reports** what didn't come over: songs whose file is missing, songs
   matched only "not for certain" (listed, never linked silently).

## What it does not do

- **Doesn't move or copy audio.** Songs inside Rekordbox's own folders
  (e.g. `~/Music/PioneerDJ/Imported from Device`) stay there, because
  Rekordbox still uses them. They're listed, and a separate "move my music"
  can come later for people who retire Rekordbox.
- **Doesn't start syncing by itself.** "Keep in step" is a button at first
  (preview, then write, with backups); automatic comes with M6b.
- **Doesn't touch Engine DJ.** Engine keeps syncing as today (from
  Rekordbox, or later from OpenCrate's library).

## The popup

> **Use OpenCrate as your main library?**
> OpenCrate copies your whole Rekordbox library (songs, playlists, cues,
> grids) into its own library and remembers which song is which. Rekordbox
> isn't changed. From then on OpenCrate keeps the two in step: changes in
> Rekordbox come into OpenCrate, and OpenCrate's changes go into Rekordbox
> (always with a backup, and only after you confirm). Your sticks keep
> working with Rekordbox and the players.
> [Cancel] [Use OpenCrate as main library]

## Open questions

1. **Only Rekordbox, or Engine DJ too?** Engine has no library id that
   claims sticks, so it can wait; but a user who only uses Engine could
   take over from Engine the same way.
2. **Analysis-file copy:** on by default (costs disk space, likely a few
   hundred MB), or off?
3. **Two computers with the same Rekordbox library** (Cloud Library Sync):
   allow a takeover on both, or warn? Writes into one `master.db` spread to
   the other.
