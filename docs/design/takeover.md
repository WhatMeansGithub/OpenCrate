# Design: OpenCrate as master (the takeover)

Status: **draft, for the developer's approval** (2026-10-27). ROADMAP M3b
"OpenCrate as master, kept in step with Rekordbox"; builds on
`two-way-sync.md` ("OpenCrate is the hub").

## Why

OpenCrate started as a way to sync a Rekordbox library to Engine DJ
without an XML export. The aim now (developer, 2026-10-27): **keep every
library on the computer in step without the user having to think about
it**, Rekordbox and Engine DJ first, Traktor, Serato, Mixxx and others
later (M9). OpenCrate's own library is the hub every library syncs with.

## What it is

An opt-in switch: Settings → Library → **Use OpenCrate as my main library**.
Turning it on runs the takeover once, for **every library on this
computer** that OpenCrate can read (today Rekordbox's `master.db` and
Engine DJ's library; each later app plugs in the same way). Afterwards
OpenCrate's library is the hub and each library is kept in step with it
in both directions. Off (the default) = OpenCrate stays a sync manager, as
today.

## The takeover writes nothing outside OpenCrate

It only reads the libraries and only writes OpenCrate's own database, so
it can't damage them, and it can be undone by turning the switch off (the
songs and playlists stay in OpenCrate's library).

## What it does, per library, in order

1. **Checks** the library opens and reads (the app may stay open: nothing
   is written to it).
2. **Imports the whole library** into OpenCrate's own library, as the
   0.1.20 import does: songs where their files are, every playlist, every
   version of cues / loops / grid / info. Songs already in OpenCrate (e.g.
   from the other library) are matched by content, not added twice.
   **Which version a song uses follows the existing Settings defaults**
   (cues: Rekordbox / Engine DJ / none; grids: the app's when there is
   one, or OpenCrate's analysis), exactly as the stick and local imports
   do. Every version is kept either way.
3. **Remembers the library's identity** (new, migration):
   - the library's own id: Rekordbox's `djmdProperty.DBID` (sticks
     exported by it carry it), Engine DJ's `Information.uuid`;
   - each song's track id in that library, as a link from the OpenCrate
     song (`track_links`), so later changes on either side reach the
     right song (today the import matches by content and keeps no ids);
   - a **baseline**: what the library held for each song and playlist at
     the takeover. The first "keep in step" compares against it, so
     nothing is mistaken for new or deleted.
4. **Keeps Rekordbox's analysis files** (waveforms, grids, cues in
   `share/PIONEER/USBANLZ`) of songs that have them: copied into
   OpenCrate's data folder, as a stick import keeps a stick's. Size shown
   first. With the copy, sticks and waveforms still work if Rekordbox is
   ever removed. (Engine DJ keeps its analysis inside its database, which
   the import already reads.)
5. **Reports** what didn't come over: songs whose file is missing, songs
   matched only "not for certain" (listed, never linked silently).

## What it does not do

- **Doesn't move or copy audio.** Songs inside an app's own folders (e.g.
  `~/Music/PioneerDJ/Imported from Device`, `Engine Library/Music`) stay
  there, because the app still uses them. They're listed; a separate "move
  my music" can come later for people who retire an app.
- **Doesn't start syncing by itself.** "Keep in step" is a button at first
  (preview, then write, with backups); automatic comes with M6b.
- **Doesn't write to a cloud-synced Rekordbox** (below).

## Rekordbox Cloud Library Sync

Rekordbox's subscription plans can sync one library across computers
through AlphaTheta's servers (the `rb_local_usn` / `usn` columns OpenCrate
already sets are part of it), with the audio in Dropbox / Google Drive. A
write OpenCrate makes into `master.db` is then uploaded and spread to every
computer: a mistake would spread too, and how it merges with edits from
the other computers is untested.

Proposal: **detect whether Cloud Library Sync is on** (how: to find out on
a real library). If it is, the takeover still works (it only reads), and
changes still come *from* Rekordbox into OpenCrate, but OpenCrate doesn't
write *into* that Rekordbox; it says why. Lifted once tested on a real
cloud-synced library.

## Engine DJ and Dropbox

Engine DJ works differently: no account-level library sync. With the
Dropbox desktop app installed, Dropbox shows up in Engine's Sync Manager as
a **destination like a USB drive**: a copy of the library in the Dropbox
folder, which Dropbox uploads file by file and players download from.

Proposal:
- An Engine library **in a Dropbox folder** is treated like a stick: synced
  to by hand, from the hub, never by automatic sync.
- A library OpenCrate reads that lives inside a **cloud folder** (Dropbox,
  Google Drive, iCloud Drive: e.g. `~/Library/CloudStorage/...`, `~/Dropbox`)
  gets a warning: a database synced file by file can end up as Dropbox's
  "conflicted copy" if two computers change it. OpenCrate's writes are
  atomic (temp file + rename), which Dropbox handles, but files set to
  "online only" can't be read until Dropbox downloads them; reported, not
  guessed around.

## Several computers

The lasting answer for several computers is **OpenCrate's own cloud sync**
(M10: own server, Dropbox, Google Drive...): OpenCrate's library is synced
between computers, and each computer's OpenCrate keeps its local
libraries in step. Then no app's own cloud sync is needed.

## The popup

> **Use OpenCrate as your main library?**
> OpenCrate copies your whole Rekordbox and Engine DJ libraries (songs,
> playlists, cues, grids) into its own library and remembers which song is
> which. Your libraries aren't changed. From then on OpenCrate keeps them
> in step: changes in one come into OpenCrate and go to the others
> (always with a backup, and only after you confirm). Your sticks keep
> working with Rekordbox, Engine DJ and the players.
> [Cancel] [Use OpenCrate as main library]

## Decisions (developer, 2026-10-27)

1. The takeover covers every library on the computer, Rekordbox and Engine
   DJ alike.
2. Existing analysis is kept, with the same Settings defaults the stick
   import uses choosing which version songs use.
3. Cloud Library Sync: developer doesn't use it; proposal above (Rekordbox's
   is also offered to Free users for up to 20 / 1,000 tracks, so many may
   have it on). Engine DJ's Dropbox: treated like a stick.
