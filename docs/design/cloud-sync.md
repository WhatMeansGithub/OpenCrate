# Cloud and multi-computer sync (agreed 2026-12-10)

Roadmap M10. Two destinations behind one interface, built side by side:

- **A folder** (the one Dropbox, Google Drive, OneDrive or iCloud Drive
  keeps on disk, or a NAS share). The service moves the files.
- **rclone**, a downloadable module (~31 MB), signed like every module:
  Dropbox first, no desktop app needed. OpenCrate writes no cloud login of
  its own; rclone does the sign-in and keeps the token in its config file in
  OpenCrate's data folder (never logged, never uploaded).

## Rules

- The live database never goes into a synced folder. Only finished copies do.
- A file in the destination is either complete or absent. A backup or
  snapshot counts only once its manifest (written last) is there.
- Each computer writes only under its own device id, so two computers never
  write the same file.
- Secrets (Discogs token, ...) are removed from anything uploaded.
- By hand only in this version; every change is previewed first.

## Layout in the destination (`OpenCrate/`)

    backups/<device id>/objects/<sha256>
    backups/<device id>/<yyyymmdd-hhmmss>/manifest.json
    devices/<device id>/snapshot.json.gz, manifest.json

## Step 1: cloud backup

The user ticks what a backup holds (`cloud::backup::Kind`; a new DJ app is a
new kind). No music files, no USB sticks.

- **OpenCrate library** (on): a `VACUUM INTO` copy, integrity-checked,
  secrets removed.
- **Rekordbox library** (on when found): `master.db` and the files that
  belong to it. Uploaded as they are, so they may hold account data.
- **Engine DJ library** (on when found): the local library's databases.
- **Rekordbox analysis files** (on): the `share` folder. Rekordbox's
  beatgrids exist only there. Sent as 64 tar archives with no timestamps, so
  an unchanged one isn't uploaded again.

DJ libraries first get a verified local backup (`backup::create`); that copy
is uploaded. A library whose app is open is left out, and the user is told.

Files are stored once per computer under their SHA-256. The manifest names
them, is written last, and records schema and app version. The newest 10
backups per computer are kept; an object goes when no remaining manifest of
that computer names it.

Restore, one part at a time, everything verified against the manifest:

- OpenCrate: staged in the data folder and swapped in at the next start; the
  database it replaces is kept beside it. This computer's secrets, device id
  and destination stay. Changes waiting to be written to DJ apps are dropped
  from the restored copy (they're out of date). A newer schema is refused.
- Rekordbox / Engine DJ library: downloaded into the local backups folder in
  its usual layout; the Backups tab restores it (`backup::restore`). Only if
  the library is at the same path on this computer.
- Analysis files: back into `share`, with Rekordbox closed. A file that
  differs is copied into `cloud-restores/` in the data folder before it is
  replaced, missing ones are added, nothing is deleted. (`backup::restore`
  only handles analysis files that still exist, alongside a database.)

## Step 2: two computers

Each computer publishes a snapshot of OpenCrate's own library: songs (info,
rating, tags, cues, loops, beatgrid) and playlists. Another computer merges
it three ways against what it last took from that computer:

- changed only there: taken; changed only here: kept;
- changed on both: a conflict, shown, and the user picks (nothing is
  overwritten silently);
- version 1 never deletes songs or playlists; removals are not carried over.

Songs are matched by a shared song id once linked; the first time by content
(same size, else artist + title + length). Uncertain matches are asked.
Paths are stored relative to each computer's music root, so the music may
live elsewhere on each.

## Step 3: music files (later)

Copy audio missing on a computer, never triggering mass downloads of
online-only placeholder files.
