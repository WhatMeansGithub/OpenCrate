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

    backups/<device id>/<yyyymmdd-hhmmss>/krate.db, manifest.json
    devices/<device id>/snapshot.json.gz, manifest.json

## Step 1: cloud backup

OpenCrate's own database (`VACUUM INTO` copy, integrity-checked, secrets
removed), with SHA-256, schema and app version in the manifest. The newest
10 per computer are kept. Restore downloads and verifies, stages the file in
the data folder and swaps it in at the next start; the database it replaces
is kept beside it. This computer's secrets and device id stay. A backup from
a newer schema is refused.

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
