# Cloud and multi-computer sync (agreed 2026-12-10)

Roadmap M10. Two destinations behind one interface, built side by side:

- **A folder** (the one Dropbox, Google Drive, OneDrive or iCloud Drive
  keeps on disk, or a NAS share). The service moves the files.
- **rclone**, a downloadable module (~31 MB), signed like every module: no
  desktop app needed. Dropbox, OneDrive, Google Drive, pCloud and Box (browser
  sign-in), WebDAV, SFTP and S3 (a form). Sign-ins are kept in
  `rclone.conf` in OpenCrate's data folder (0600; never logged, never
  uploaded). See `cloud::services`:
  - An account is tried against a temporary config before it is saved.
  - Secrets never go on rclone's command line.
  - SFTP: the server key is pinned on first connect (`host_keys`); a changed
    key is refused until the user disconnects.
  - Google Drive uses OpenCrate's own OAuth client, scope `drive.file`:
    build with `OPENCRATE_GOOGLE_CLIENT_ID` and `…_SECRET`, or put the JSON
    Google Console downloads for a "Desktop app" client in the data folder as
    `google-client.json`. Never in the repo. The Drive API must be enabled
    for that project.

## Rules

- The live database never goes into a synced folder. Only finished copies do.
- A file in the destination is either complete or absent. A backup or
  snapshot counts only once its manifest (written last) is there.
- Each computer writes only under its own device id, so two computers never
  write the same file.
- Secrets (Discogs token, ...) are removed from anything uploaded.
- By hand only in this version; every change is previewed first.

## Layout in the destination (`OpenCrate/`)

    backups/<device id>/objects/<sha256>        libraries and music files
    backups/<device id>/<yyyymmdd-hhmmss>/manifest.json
    devices/<device id>/snapshot.json.gz, manifest.json

## Step 1: cloud backup

The user ticks what a backup holds (`cloud::backup::Kind`; a new DJ app is a
new kind). No USB sticks.

- **OpenCrate library** (on): a `VACUUM INTO` copy, integrity-checked,
  secrets removed.
- **Rekordbox library** (on when found): `master.db` and the files that
  belong to it. Uploaded as they are, so they may hold account data.
- **Engine DJ library** (on when found): the local library's databases.
- **Rekordbox analysis files** (on): the `share` folder. Rekordbox's
  beatgrids exist only there. Sent as 64 tar archives with no timestamps, so
  an unchanged one isn't uploaded again.
- **Music files** (on): the audio files the libraries list, see below.

DJ libraries first get a verified local backup (`backup::create`); that copy
is uploaded. A library whose app is open is left out, and the user is told. An
automatic run makes its copy in a temporary folder, so that frequent runs
don't push the backups made before writes out of the Backups tab.

Files are stored once per computer under their SHA-256. The manifest names
them, is written last, and records schema and app version, and whether the run
was automatic. Kept per computer: the newest 5 backups, the newest of each of
the last 14 (UTC) days that have one, and the newest 5 made by hand. An object
goes when no remaining manifest of that computer names it; if any manifest
can't be read, no object is deleted.

### Music files

- Order: libraries, then their manifest, then the music, then the manifest
  again with the music in it. A full or failing cloud, or a stop, never costs
  the library backup, and what goes wrong with the music is a warning
  (`Backup.warnings`), not a failed backup.
- A file is not read again while its path, size and change time are the same
  (`music-hashes.json` in the work folder). Objects already there are not
  uploaded again, so an interrupted run continues where it was. The manifest
  names them from the first write on, and is saved again every 100 files or
  1 GB, so a crash leaves little unnamed (unnamed objects go at the next
  tidy-up).
- A file that can't be copied now (missing, online-only, no room, stopped)
  keeps the copy the previous backup had, so a file lost on this computer
  doesn't drop out of the cloud as old backups are removed. It does once no
  library lists it any more, or music is switched off.
- Online-only placeholders (macOS dataless, `.name.icloud`, Windows recall
  attributes) are never opened: that would download them.
- Free space is asked first (folder: the disk it is on; rclone:
  `about --json`; some services don't say). 500 MB stay free for later
  library backups. Files are copied while they fit; the rest are named in a
  warning with their size. A disk-full or quota error ends the music.
- Three failed uploads in a row end the music. A file that changed while it
  was uploaded is thrown away and taken next time.
- Music is copied one file at a time (one rclone run each).

Restore, one part at a time, everything verified against the manifest:

- OpenCrate: staged in the data folder and swapped in at the next start; the
  database it replaces is kept beside it. This computer's secrets, device id
  and destination stay. Changes waiting to be written to DJ apps are dropped
  from the restored copy (they're out of date). A newer schema is refused.
- Rekordbox / Engine DJ library: downloaded into the local backups folder in
  its usual layout; the Backups tab restores it (`backup::restore`). Only if
  the library is at the same path on this computer.
- Music: only files missing at their original path are copied back (checked,
  written under a temporary name, then moved into place). Nothing is
  overwritten or deleted; files that are there but differ are counted. The
  manifest comes from outside, so only absolute paths of audio files without
  `..` are accepted, and nothing is created for a drive that isn't connected.
  Restoring to other paths on another computer isn't possible yet.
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

## Step 3: music between computers (later)

Copy audio missing on the other computer (step 1 only puts files back where
they were), never triggering mass downloads of online-only placeholder
files.
