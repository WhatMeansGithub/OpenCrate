# OpenCrate

A free, open-source DJ library manager. It brings your Rekordbox, Engine DJ
and Traktor libraries together on your computer, so you can browse, tidy and
sync playlists, cues, loops and beatgrids between them.

**[Download](https://opencrate.app/download.html)** ·
[Website](https://opencrate.app) ·
[User manual](https://opencrate.app/manual.html) ·
[What's new](https://opencrate.app/whats-new.html) ·
[FAQ](https://opencrate.app/faq.html) ·
[Donate](https://ko-fi.com/whatmeansgithub)

> **OpenCrate is in alpha.** It backs up your DJ libraries before it writes to
> them, but keep your own backups too, and check your library before a gig.

![OpenCrate showing a music library with colour waveforms and two decks](https://opencrate.app/assets/screens/hero.webp)

## What it does

- **One library:** import Rekordbox (6 and 7, or XML), Engine DJ and Traktor
  and browse them in one fast list, with search, ratings, your own tags and
  smart playlists.
- **Sync between apps:** move playlists, cues, loops and beatgrids to Engine
  DJ or Traktor, or from OpenCrate into Rekordbox, with a preview before
  anything is written.
- **Mix and match:** keep every version of a song's cues and beatgrid and pick
  which one to use, for example Rekordbox's cues on OpenCrate's grid.
- **Tidy:** fix messy titles, artists and genres, find missing artwork and
  tags, and check for the files that break imports on players.
- **Play and prepare:** up to four decks with colour waveforms, hot cues,
  loops, beatgrid editing, a mixer with crossfader and headphone cue, plus BPM
  and key analysis (an estimate: check it before a gig). DJ controllers (MIDI)
  and timecode vinyl (DVS) can drive the decks; both are new and tried on very
  little hardware so far.
- **USB sticks:** export playlists for Pioneer and Denon players, import from
  sticks, and let Denon players browse your library over the network.
- **Convert audio** between AIFF, FLAC, WAV, ALAC, AAC and MP3.
- **Backups:** every change can be undone, and you can back up to Dropbox,
  Google Drive, OneDrive, iCloud Drive, your own server and more.

| | |
|---|---|
| ![Syncing playlists from Rekordbox to Engine DJ](https://opencrate.app/assets/screens/sync.webp) | ![Tidy's list of smart fixes](https://opencrate.app/assets/screens/tidy.webp) |
| ![The player with cues and beatgrid](https://opencrate.app/assets/screens/player.webp) | ![Cloud backup settings](https://opencrate.app/assets/screens/cloud.webp) |

## Install

Get the latest from the [download page](https://opencrate.app/download.html):
Apple Silicon Macs (M1 or newer), Intel Macs, Windows and 64-bit Linux (`.deb`
and `.rpm`). The Apple Silicon Mac version is the one in daily use; the other
downloads are test builds that haven't been tried by hand yet, and they don't
update themselves.

The app isn't signed by Apple yet. If macOS won't open it, go to **System
Settings → Privacy & Security** and click **Open Anyway**.

OpenCrate has no account, ads or tracking. See the
[privacy policy](https://opencrate.app/privacy.html) for the few cases where
it goes online.

## Keeping your library safe

- Reading and browsing never change a DJ library.
- Before any write, the library is copied and the copy is verified.
- Syncs and fixes show a preview and write only when you confirm.
- Your audio is never re-encoded in place, and removing files is always a
  separate step you choose.

## Reporting problems

[Open an issue](https://github.com/WhatMeansGithub/OpenCrate-releases/issues)
with what you did, what you expected and what happened. **Settings → About →
Copy log** gives you a log to paste in.

## Building from source

OpenCrate is a [Tauri 2](https://tauri.app) app: a Rust core and backend with
a SvelteKit and TypeScript interface. You need:

- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) (LTS)
- Tauri's [system prerequisites](https://tauri.app/start/prerequisites/); on
  Windows also [NASM](https://www.nasm.us)

```sh
npm ci
scripts/fetch-ffmpeg.sh    # downloads the pinned FFmpeg that gets bundled
npm run tauri dev          # run with hot reload
```

```sh
cargo test --workspace     # Rust tests
cargo clippy --workspace   # Rust lints
npm run check              # TypeScript and Svelte checks
```

| Folder | Contents |
|---|---|
| `crates/krate-core` | All non-UI logic: reading and writing DJ libraries, backups, audio |
| `src-tauri` | The desktop shell and its commands |
| `src` | The interface |
| `vendor` | Patched copies of third-party crates |

## Licence

[GPL-3.0](LICENSE). The bundled FFmpeg is an
[LGPL build](src-tauri/binaries/FFMPEG-LICENSE.md).

OpenCrate is not affiliated with AlphaTheta (Rekordbox), inMusic (Engine DJ)
or Native Instruments (Traktor).
