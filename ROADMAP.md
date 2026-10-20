# Krate Roadmap

Krate is a cross-platform (macOS + Windows) DJ library manager: Tauri v2, Rust
core (`krate-core`), SvelteKit + TypeScript UI, SQLite. Goal: a fast,
lightweight one-stop shop for DJs that manages every DJ app's library from one
place. Licence: GPL-3.0.

CLAUDE.md holds the architecture, safety rules and conventions; this file holds
**what's done and what's next**. Keep both up to date. Status reflects the code
as of 0.1.5 (branch `tahoe-fixes`, which contains `cue-grid-editing`).

Legend: `[x]` done · `[~]` partly done · `[ ]` not started

## Non-negotiable principles

1. **Never corrupt a user's library or music.** Backup before every write,
   refuse to write while the DJ app is running, verify after writing, restore
   must work.
2. **Stay fast and small.** Startup speed and library navigation are Krate's
   selling points. Core installer budget: 15 MB, enforced in CI.
3. **Modular by design.** Every feature lives in its own folder (Rust core
   and UI) and registers itself, so it can be changed or removed without
   touching the rest. Small features are core and always on (measured: all
   of today's features add ~3 MB and do no work until used). **Only big
   parts are optional, as on-demand modules**: cloud/server sync, store
   integrations (Bandcamp/Beatport), analysis engines and ML models,
   fingerprinting, FFmpeg, rclone. Separate programs downloaded on first
   use, signature and checksum verified, removable in Settings, and Krate
   works without them.
4. **Never silently drop data.** Anything that doesn't translate between apps
   stays in Krate's model and the user sees a warning.
5. **Check licences before adding a dependency.** Krate is GPL-3.0, so GPL and
   AGPL-3.0 components are compatible; still flag anything unclear.

---

## Module tiers

Which features live where, to keep the core small (principle 3):

- **Built into the core:** library reading, writing and sync for every supported
  app; playlists, tags and smart playlists; player and waveforms (Symphonia);
  backups and restore; Tidy; relinking and metadata duplicate finding; rename by
  template; USB export, incremental sync, checks and preference profiles; inbox
  folder; play history; tracklist export.
- **Core features whose heavy part is a module (downloaded on first use):**
  file conversion (FFmpeg); analysis: BPM, key, beatgrid, energy, auto cues,
  loudness and fake lossless detection (analysis engine); audio fingerprinting
  for duplicates and relinking; online tag and artwork lookup (cache).
- **Optional extras (off by default, turned on in Settings):** Bandcamp /
  Beatport downloads; cloud and multi-computer sync and cloud backup (incl.
  rclone if used); stem export (ML models); next-track suggestions; controller
  support and set recording. Phone companion is a separate app.

The module system (M2) must exist before M3 (analysis) and M5 (conversion).

---

## Done (0.1.0 – 0.1.5)

**Libraries and sync**
- [x] Rekordbox XML parser; Rekordbox `master.db` import via `rbox`; Engine DJ import
- [x] Rekordbox USB export reading (`parsers/rekordbox_usb.rs`)
- [x] Krate's own library DB with migrations; separate dev database; "Please update Krate" on newer schema
- [x] Libraries refresh automatically on startup and after sync / Tidy / restore
- [x] Sync Rekordbox → Engine DJ: full library or selected playlists, Merge / Rewrite, fill-gaps-only, optional overwrite of cues & grids, hot/memory cue options, duplicate cues, beatgrid lock, preview before writing
- [x] MP3 cue offset rule Rekordbox ↔ Engine (2292 / 229 samples, measured on 142 MP3s)
- [x] Native Rekordbox `master.db` writes (Tidy): only changed columns, `rb_local_usn` / `localUpdateCount`, `TrackInfoUpdated`, `updated_at`

**Safety**
- [x] Verified backups before every write, proof-of-backup type, keep 20 per library, dedupe identical backups
- [x] Backups screen: diff since backup, restore (current state backed up first)
- [x] Byte-exact audio file backups (tags + artwork, or whole file); tag-change history with undo
- [x] Refuse to write while Rekordbox / Engine DJ is open; status bar shows each app's state
- [x] Integrity check and read-back after writing, auto-restore on failure
- [x] Fixture tests for every parser/writer (`crates/krate-core/tests/`, real libraries in git-ignored `test-libraries/`)

**Tidy (library cleanup)**
- [x] Smart fixes checklist (mojibake, entities, promo text, URLs, characters, track numbers, artist split, mix parentheses, remixer, casing, spacing) with preview, stop, stop-and-undo
- [x] Genres and Artists: rename / merge / remove
- [x] Health (file checks): missing/empty/changed files, NFC/NFD, `._` files, risky names, formats, ID3v2.2, artwork, duplicates (metadata), long paths, high sample rates
- [x] WAV RIFF INFO tags kept in step for Rekordbox; "Reload Tag" helper playlists (M3U8)
- [x] Check USB stick: file system, contents, junk, track problems with export position; delete only selected junk

**Player**
- [x] Rust audio engine with Symphonia decoding, audio output device choice
- [x] 1 and 2 deck layouts, scrolling and overview waveforms (Blue / Tri-band / RGB), tile-cached rendering, mini waveforms in the track list
- [x] CDJ-style CUE, hot cues A–H, memory cues, auto cue, scratching, quantize
- [x] Sync, master, phase meter, pitch bend, tempo fader with ranges, keylock, key shift, key sync
- [x] EQ modelled on DJM-900NXS2, DJM-A9, DJM-V10, Euphonia, Xone:92, Xone:96 (knobs or kills)
- [x] Edit hot cues, memory cues and beatgrids in Krate (saved in Krate, with undo)
- [x] Audio output health check: the player says when the output doesn't start or stops
- [x] macOS Tahoe fixes: waveform canvases pinned (no layout feedback), saved waveform style applied at startup, decks start at normal tempo

**UI and app**
- [x] Virtualised track table; resizable / reorderable columns; collapsible sidebar; album art column; track list size
- [x] Themes (dark, light, gray, high contrast, Winamp); settings sidebar
- [x] Release workflow: macOS (Apple Silicon + Intel) and Windows installers into public `krate-releases`, ad-hoc macOS signing
- [x] Signed self-updater (auto / notify / off); What's new banners; user manual and changelog

---

## Release stages

**Alpha (now, tags `vX.Y.Z-alpha`):** for the developer and a few testers.
Each platform is published as soon as its build finishes.

**Beta** starts when Krate can be someone's everyday library tool between
Rekordbox and Engine DJ without known ways to lose data:
- M1 done: cues, memory cues, loops and beatgrids round-trip both ways
  (Krate ↔ Engine DJ ↔ Rekordbox, including Rekordbox's analysis files)
- M2 done: restore round-trip test, log file for bug reports, CSP, size budget
- M4 done: playlist editing and Engine DJ → Rekordbox sync
- M6's USB parts done and tested on real players (Devices, Rekordbox USB
  export, Engine stick sync)
- Not required for beta: analysis (M3), conversion (M5), more apps (M9),
  cloud (M10)

**When beta starts (checklist):**
- [ ] Release workflow back to publishing once all builds are in (revert
      the per-platform publishing in `.github/workflows/release.yml`; keep
      the updater's "not ready yet" handling, it does no harm)
- [ ] Tags become `vX.Y.Z-beta`; release notes' alpha warning reworded
- [ ] Code signing (Apple Developer ID, Windows) so testers don't need
      "Open Anyway" (moved up from M11)
- [ ] A short "known limitations" section in the manual

## Next, in priority order

### M1 — Finish what's in progress
- [x] Save cues and beatgrids edited in Krate to Engine DJ (preview, backup, Engine closed, integrity check; hot cues replace Engine's, memory cues stay in Krate, loops untouched)
- [x] Saving edits lives in Sync → Cue & grid edits: every edited track with its status in the chosen Engine library (local or USB), tick which to save; the deck's EDITED menu links there
- [x] Save cues to Rekordbox `master.db` (`djmdCue`): rows reused / inserted / marked deleted, `CueUpdated`, change counter, read-back check; colours only where the colour number is confirmed (else default green); Cloud Library Sync noted in the preview. **Needs the developer's test in Rekordbox + a USB export**
- [x] Save beatgrids to Rekordbox (ANLZ): as Rekordbox 7 does on a grid edit (observed on "1 Luna Bay", fixture `test-libraries/rekordbox-grid-edit`): PQTZ rewritten, PQT2 in `.EXT` emptied to its header, `contentFile` Hash (MD5) / Size, `AnalysisUpdated` + files; ANLZ files backed up with the database (`anlz.json`) and restored with it. Rewrite verified byte-identical to Rekordbox's
- [ ] ANLZ cue copy, if the USB test shows Rekordbox doesn't rebuild it; confirm more `ColorTableIndex` colours (needs the developer's USB test). Checked 2026-10-20 on the test library (815 tracks): Rekordbox 7 keeps **no** cues in its local ANLZ files (PCOB/PCO2 empty for every track, while `djmdCue` has 25 hot cues), so a USB export must build the stick's cue lists from `master.db`: Krate most likely needs no ANLZ cue writing. The library only uses colour numbers 8, 21, 22, 36, 43 (all confirmed). One combined test confirms both: export a Krate-edited track plus two tracks with hot cues A–H in all 16 Rekordbox colours to a stick; the stick's PCO2 holds each cue's colour number and RGB
- [x] Rename cues (CUES list: name, colour, delete, go to every cue and saved loop)
- [x] Startup: offer DJ libraries found on this computer that aren't in Krate yet (banner: add / not now / don't ask again; ignored list in Settings → General); new apps join through `apps::all`. Imported libraries also refresh when Krate's window gets focus
- [x] Tidy: changes whose library value changed since the preview are left out and listed
- [x] Track list: Format, Bitrate and Label columns; right-click the column headers to show or hide columns
- [x] Loops in the player: loop in / out, reloop / exit, auto beat loops (1/4 to 32 beats, quantized), halve / double; show and call the library's saved loops (Rekordbox hot cue and memory loops, Engine's 8 loop slots); set, delete and recolour saved loops (saved in Krate with undo, like cues); save them in Sync → Cue & grid edits (Engine: loops replace Engine's; Rekordbox: with the cue writer)
- [x] Detect Rekordbox Cloud Library Sync before writing cues to `master.db` and warn (Tidy too)

### M2 — Safety and foundations still missing
- [x] CI size budget: fail the release build if the core installer exceeds 15 MB
- [x] Feature structure: each feature in its own folder (Rust + UI), self-registering (tabs, settings pages, panels, hooks), no cross-feature imports; `commands.rs` split per feature
- [x] Module system: modules are separate programs/data; catalogue (`modules.json` in `krate-releases`: version, per-platform URL, size, SHA-256, minimum app version), signed with Krate's key; download on first use, verify, install to the app data folder, remove from Settings → Modules; graceful fallback ("Download module (N MB)", `NeedsModule.svelte`) (needed before M3/M5). Publishing a module: sign the archive and `modules.json` with `tauri signer sign` (same key as updates), upload `modules.json` + `modules.json.sig` to `krate-releases`
- [x] Release workflow: each platform is published as soon as its build finishes (alpha only; revert at beta, see Release stages)
- [x] Structured logging to a file, with "Copy log" in Settings → About for bug reports
- [x] Automated restore round-trip test: back up → modify → restore → verify identical
- [x] Set a real CSP in `tauri.conf.json` (violations are logged)

### M3 — Analysis module (last blocker for replacing Rekordbox)
- [ ] Evaluate engines (Essentia, libKeyFinder, aubio, others) on accuracy, size and licence; report before choosing
- [ ] BPM, key and beatgrid detection for tracks with no analysis, including tempo drift
- [ ] Krate's own waveform generation for unanalysed tracks (currently only Rekordbox / Engine analysis is shown)
- [ ] Energy and loudness analysis
- [ ] Auto cue points at phrase starts, drops and breakdowns
- [ ] Fake lossless detection (frequency cutoff)

### M4 — Playlist editing and more sync directions
- [ ] Create, rename, reorder and delete playlists and folders inside Krate
- [ ] Edit star ratings in Krate (click the stars in the track list, or a shortcut on the selected tracks), saved like Tidy's changes: Rekordbox `master.db` (`djmdContent.Rating`, as Rekordbox writes it), Engine DJ (`Track.rating`) and the audio file's tags (the rating frame each app reads), all backed up first; same path later for other track info (comment, genre, colour)
- [ ] Sync Engine DJ → Rekordbox
- [ ] Sync straight onto an Engine DJ USB stick, copying the music too
- [ ] Custom tags and smart playlists (tags, BPM, key, energy, dates)

### M5 — File conversion module
- [ ] FFmpeg as an on-demand module (`audio/ffmpeg.rs` is a stub); prefer an LGPL build
- [ ] FLAC, AIFF, WAV, MP3, AAC, ALAC and more; preserve tags and artwork
- [ ] Update paths in every connected library afterwards, keeping cues and grids; apply the MP3 offset rule
- [ ] Batch conversion with preview and default format; originals removed only by explicit user action

### M6 — USB export and devices
- [ ] **Devices** in the sidebar: detect connected sticks (Rekordbox export, Engine Library) and list them under a Devices heading; browse their playlists and tracks like a library (read-only first; Krate already reads Rekordbox USB exports)
- [ ] Write playlists to a stick from the sidebar (drag playlists onto the device): Engine DJ sticks via the USB sync below, Rekordbox sticks via the export below
- [ ] Rekordbox USB export (export DB + ANLZ files via `rbox`), readable by CDJs
- [ ] Incremental USB sync (copy only changes)
- [ ] Pre-gig check extended: every file readable, analysed, supported by the target player
- [ ] Player preferences, later stage (can break things, so last in M6): edit the settings each app gives its external players, exactly as that app does. Rekordbox USB profiles (MYSETTING.DAT, MYSETTING2.DAT, DJMMYSETTING.DAT, DEVSETTING.DAT), Engine DJ's player settings, and each further supported app's; named profiles, validated before writing, backed up
- [ ] Investigate what Engine DJ writes to a stick for player preferences; report back
- [ ] Ask the developer to test on real hardware before marking anything here done

### M7 — Library health, round two
- [ ] Smart fixes: remove the artist from the title when it repeats the artist field ("Cristina Lazic - Jumpin' (Original Mix)" with artist "Cristina Lazic"; today the split only runs on tracks without an artist)
- [ ] Smart fixes: remove a store-style label suffix from the title when it matches the label or the album's "… - Label" part ("Jumpin' (Original Mix) - Bamboleo", album "Cabeza Ep - Bamboleo Records")
- [ ] Online lookup: AcoustID + MusicBrainz + Cover Art Archive, Discogs (user token), iTunes artwork; respect rate limits
- [ ] Shrink embedded artwork for players
- [ ] Relink missing files (fingerprint when available, metadata otherwise)
- [ ] Duplicate detection by audio fingerprint
- [ ] Rename and organize files by template, with preview
- [ ] Play history across apps; "not played in X months"; tracklist export
- [ ] Scheduled backups

### M8 — Import pipeline
- [ ] Watched inbox folder: convert to default format, organize, tag, add to playlists, sync
- [ ] Settings: target folder, default format, optional per-track subfolders, auto-add to playlists
- [ ] Optional: Bandcamp / Beatport purchase downloads (purchases only, store's own login page, sessions in OS keychain, never passwords). Check terms of service and report first.

### M9 — More DJ apps
- [ ] Traktor (`collection.nml`)
- [ ] VirtualDJ (`database.xml`, per-drive databases)
- [ ] Serato: investigate the 4.0 library format and cue/grid tags in audio files first; back up files before writing
- [ ] Mixxx (SQLite)
- [ ] Translation warnings for anything that doesn't map cleanly

### M10 — Cloud and multi-computer sync
- [ ] Library sync via exported change files (never live databases in synced folders)
- [ ] Per-machine music root for relative paths
- [ ] Detect online-only placeholder files; never trigger mass downloads; warn before gigs
- [ ] Self-hosted / cloud backends (evaluate OpenDAL or an rclone module); cloud backup

### M11 — Later
- [ ] Hot cue behaviour setting (Settings → Player & mixer): toggle (tap jumps and plays, today's) or hold (plays while held, back to the cue on release, like CDJ cue)
- [ ] Mixing extras: crossfader, beat jump, filter and effects, headphone cue output, keyboard shortcuts
- [ ] DJ controller support and set recording
- [ ] Next-track suggestions; stem export (ML module)
- [ ] Code signing (Apple Developer ID, Windows) to remove first-launch warnings (wanted before beta, see Release stages)
- [ ] Phone companion app

---

## How to work on this

- Follow CLAUDE.md (branches, no direct `main` changes without approval, manual and changelog updated in the same branch).
- One milestone at a time, in order, unless the developer says otherwise. Start each with a short plan and wait for approval.
- Tick boxes here in the same branch as the work; move items to "Done" at release.
- When something needs real software or hardware to verify (Rekordbox opening a library, a CDJ reading a stick), stop and say exactly what to test.
