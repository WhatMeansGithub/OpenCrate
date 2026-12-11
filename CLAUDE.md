# OpenCrate

Cross-platform (macOS + Windows) DJ library manager, similar to Lexicon DJ.
Tauri v2 desktop app: Rust backend, SvelteKit (SPA mode) + TypeScript frontend,
SQLite for OpenCrate's own library database.

**Priorities, in order:** never corrupt a user's library → low memory use → fast startup.

The developer is an experienced Python programmer who is new to Rust. Explain
non-obvious Rust (ownership, lifetimes, traits, error handling) briefly when
introducing it, and prefer clear, idiomatic code over clever code.

**Licence:** personal use for now. If ever released it will be free and
open-source; GPL-3.0 (required by `rbox`) is acceptable.

## Version 1 scope

1. Import Rekordbox (XML first, later `master.db`) and Engine DJ libraries
2. Unified UI to browse, search and manage playlists
3. Track playback with waveform
4. Convert playlists, cues, loops and beatgrids between Rekordbox and Engine DJ
5. Automatic backups of DJ app libraries before any write
6. Audio file conversion via bundled FFmpeg, updating library paths afterwards

Additions agreed after scaffolding: scheduled backups with restore, Engine DJ
USB drives as sync targets, (later) Rekordbox USB export via `rbox`, and
**library sanitization**: find and fix tracks/playlists that break imports on
other gear (e.g. a Denon player's direct Rekordbox USB import dies silently at
one track on an HFS+ stick) - bad characters, Unicode normalisation, path
lengths, missing/corrupt files, oversized artwork, unsupported formats.
Also agreed: editing track info in OpenCrate (star ratings first), written to
Rekordbox, Engine DJ and the file tags with the same safety as Tidy.

## Cleanup design (agreed)

UI tab **Tidy** (modelled on Lexicon DJ's Cleanup), sections: **Smart fixes** (a
checklist of text fixes run together in a fixed order: repair mojibake, decode
entities, remove promo text / URLs, replace characters with spaces, remove
number prefixes, split artist from title, mix parentheses, fill remixer, fix
casing, tidy spacing), **Genres** and **Artists** (values with counts;
rename/merge/remove), and **Health** (read-only file checks: missing/empty/
changed files, NFC/NFD path mismatches, `._` AppleDouble files, duplicates,
unusual formats, oversized/odd artwork). Every fix previews first.

- Tidy works on libraries **on this computer** (Rekordbox database, Engine).
  Not on Rekordbox XML (snapshots can be older than the tags) and not on USB
  sticks (exported copies; fix the source, then re-export/sync). Sticks get a
  separate read-only "Check USB stick" with only harmless repairs (e.g.
  deleting `._` junk).

- Applying writes **audio file tags** (via a tag library; audio data is never
  re-encoded), **Engine DJ's database** and (setting, on by default)
  **Rekordbox's `master.db`**, each with a verified backup. The master.db
  writer (`convert::rekordbox_db`) mimics Rekordbox's own tag edits: only
  changed columns, lookup rows reused/created, `rb_local_usn` from
  `agentRegistry.localUpdateCount`, `TrackInfoUpdated` + 1, `updated_at`.
  Rekordbox must be closed. With the setting off, Rekordbox picks changes up
  via its own "Reload Tag". Re-verify against a real library whenever
  Rekordbox updates (`tests/rekordbox_write_fixtures.rs`, `KRATE_MASTER_DB`).
- Before changing an audio file, back up its **tags + artwork** (default) or the
  **whole file** (setting), so every change can be undone.
- Online lookup: AcoustID (audio fingerprint) + MusicBrainz + Cover Art
  Archive, Discogs (user token), iTunes Search for artwork. Respect rate limits
  (MusicBrainz 1 req/s, proper User-Agent). No Beatport scraping, no Spotify.
- Artwork: download/apply, and separately shrink embedded artwork to a small
  baseline JPEG for players.

## Sync design (agreed)

Sync = parse source → model → write target, through `backup` + `convert`.
Options, modelled on Lexicon DJ's sync screen:

- **Source / target:** Rekordbox (`master.db` or XML), Engine DJ local
  library, Engine DJ USB drive (a drive's `Engine Library` folder).
- **Scope:** full library, or selected playlists.
- **Mode:** **Merge (default)** - add missing tracks, playlists and playlist
  entries; never delete anything in the target. **Rewrite** - make the target's
  playlists match the source exactly (explicit opt-in, with a warning).
- **Existing tracks in Merge:** fill gaps only - add cues to free slots and
  beatgrids where the target has none; never overwrite target data. A separate
  "overwrite cues & beatgrids from source" checkbox opts in to replacing.
- **Cues:** hot cues only / memory cues only / both (Engine has no memory
  cues, so they map into free hot cue slots); keep or drop duplicate cues.
- **Engine options:** beatgrid lock handling, include album art.
- **Backup is always on** (unlike Lexicon, not an option) - see safety rules.
- **Preview before writing:** show what will be added/changed/removed and
  write only after the user confirms.
- Tracks are matched across apps by file path; MP3 cue offset applies (below).

Sticks and devices are only ever synced or exported to by hand (never
by automatic sync), always from the library on the computer. Importing a
stick's playlists into the computer's library is also by hand only, and
only adds.

Out of scope for v1: other DJ apps (Serato, Traktor, VirtualDJ), streaming
services, cloud sync, mobile.

## Track data versions and stick import (agreed 2026-10-26)

Goal: OpenCrate can replace Rekordbox and Engine DJ entirely (the
developer's aim), but other users keep using them, so every use case
stays open. Safety first: only data that is matched for certain is ever
applied; nothing is overwritten without being kept.

- **A song and its DJ data are separate.** A song is one audio file in
  OpenCrate's library. Each song keeps **every version** of its DJ data it
  has met: cues/loops, beatgrid and track info from Rekordbox's library,
  Engine DJ's, each stick library (OneLibrary, Device Library, Engine DJ
  on a stick, remembered with the stick's name) and OpenCrate's own
  analysis/edits. Nothing is thrown away; the user picks which version
  OpenCrate uses, per song, and can switch later.
- **Defaults are settings**, each with "none / OpenCrate's own":
  - Cues: Rekordbox / Engine DJ / none (make your own in OpenCrate), and
    whether a stick's version or the computer's library wins.
  - Beatgrids: "use Rekordbox/Engine grids when there are any" or
    "OpenCrate analyses"; every grid is kept either way.
  - Duplicates: what a merge keeps (Rekordbox / Engine / OpenCrate data).
- **Songs are matched by content**, not file name: the same audio
  (size + audio data, else artist + title + length) across all of a
  stick's libraries and OpenCrate's library. Uncertain matches are shown
  for the user to confirm, never applied silently.
- **Import from stick:** tick the stick's libraries (all present ones on
  by default) → one playlist tree with badges for which library has each
  → songs summary (already in OpenCrate / new, size to copy / duplicate
  copies on the stick) → preview → import. Audio only the stick has is
  copied to the import folder; local files stay where they are.
- **Duplicate copies on a stick** are reported as a warning; cleaning
  them up belongs to Check USB stick (later).
- **Duplicate songs in OpenCrate:** a merge action, with a default
  (setting) for whose data the merged song uses; every version is kept.

## Layout

```
Cargo.toml              Cargo workspace root (shared lockfile, target/, release profile)
crates/krate-core/      All non-UI logic. MUST NOT depend on tauri.
  src/model/            Unified, app-neutral types (Track, Playlist, Cue, Loop, BeatGrid)
  src/library/          OpenCrate's own SQLite DB + migrations
  src/parsers/          Read-only readers: DJ app → model (rekordbox_xml, engine_dj)
  src/convert/          Writers + mapping rules: model → DJ app
  src/backup/           Backups of DJ app libraries
  src/audio/            Waveform generation, FFmpeg conversion
  src/analysis/         Track analysis (M3); `bench` scores an analyser against
                        a reference library (examples/analysis_bench.rs)
  src/error.rs          The crate's single Error enum + Result alias
src-tauri/              Thin Tauri shell: window, IPC commands, bundling config
  src/state.rs          AppState, CommandError, shared helpers
  src/features/         One file per feature (#[tauri::command] fns - call into
                        krate-core, nothing more)
  src/lib.rs            Setup + the command list, grouped per feature
  tauri.conf.json       App/window/bundle config
  capabilities/         Permissions granted to the webview (keep minimal)
src/                    SvelteKit frontend
  lib/api.ts            Shared IPC wrappers and types (library, settings, app)
  lib/features/<name>/  One folder per feature: components, api.ts (its IPC
                        wrappers), feature.ts (tab / settings pages / panel /
                        init hooks); features/index.ts lists them
  lib/ui.svelte.ts      Display state shared by features
  routes/               Pages (builds tabs and panels from the feature list)
```

## Commands

```sh
npm run tauri dev          # run the app with hot reload (frontend + Rust)
npm run tauri build        # release build + installer
npm run check              # svelte-check / TypeScript
cargo test --workspace     # Rust tests (core tests need no GUI)
cargo clippy --workspace   # Rust lints - keep clean
cargo fmt --all            # Rust formatting
```

## Library safety rules (non-negotiable)

- Parsers open DJ app files **read-only** (SQLite: `SQLITE_OPEN_READ_ONLY`).
- Before any write to a DJ app library, `backup` copies it into a timestamped
  folder and verifies the copy. Writers take a proof-of-backup value as an
  argument so skipping the backup is a compile error.
- Write to a temp file in the same directory, fsync, then atomically rename.
  For SQLite targets, use a transaction and run `PRAGMA integrity_check` after.
- Refuse to write if the DJ app appears to be running (its DB is locked/in use).
- Never delete a user's audio files. FFmpeg conversion writes a new file;
  removal of originals is a separate, explicit user action.
- Test against copies of real libraries kept in `test-libraries/` (git-ignored);
  never against the user's live library.

## Conventions

**Rust**
- Logic goes in `krate-core`; `src-tauri` only adapts it to IPC.
- Return `krate_core::Result<T>`; use `?` to propagate. No `unwrap()`/`expect()`
  outside tests and `main` startup.
- Errors use `thiserror`; add a variant to `Error` rather than stringly-typed errors.
- Logging (`krate_core::logging`, the `log` macros): `log::info!` for every
  operation that changes a library, files or backups; errors shown to the
  user are logged automatically (`CommandError`'s `Serialize`). Never log
  credentials, tokens or the agentRegistry contents.
- Downloadable modules (`krate_core::modules`): archives and the catalogue
  are signed with the update key; never install anything unverified.
- Unit tests sit in the same file (`#[cfg(test)] mod tests`); fixture-based
  tests in `crates/krate-core/tests/`.
- Model times are milliseconds (`f64`); app-specific units are converted at the
  parser/writer boundary only.
- MP3 timing differs between apps. Engine DJ position = Rekordbox position
  minus 2292 samples if the MP3 has a Xing/Info header frame tagged `LAME` or
  `Lavc`, else minus 229 samples (measured on 142 real MP3s; 141 fit). See
  `audio::mp3`. Parsers store each app's values as-is; converters apply the
  offset. WAV/AIFF/FLAC match exactly.
- Rekordbox reads WAV tags only from the RIFF `LIST INFO` chunk, not the ID3
  chunk; the tag writer keeps both in step (creating INFO if missing).
- Heavy work (parsing, waveforms, FFmpeg) runs off the main thread
  (`tauri::async_runtime::spawn_blocking` or async commands) and reports progress
  via Tauri events.
- Rekordbox XML is parsed directly with `quick-xml` (streaming). Use the `rbox`
  crate for Rekordbox `master.db` and ANLZ files. Engine DJ is read/written
  directly with `rusqlite`.
- `rbox` is vendored in `vendor/rbox` (its repository is gone; see
  `vendor/rbox/KRATE-VENDORED.md`), patched to `libsqlite3-sys` 0.38 so
  it shares one SQLite native lib (SQLCipher, vendored OpenSSL) with
  rusqlite 0.40. Only one SQLite native lib may be linked: bump rbox's
  `libsqlite3-sys` and rusqlite together. OpenCrate's own DB is unencrypted,
  i.e. plain SQLite.
- `baken-export` (MIT, stick export writers) is vendored in
  `vendor/baken-export` (`KRATE-VENDORED.md`, `[patch.crates-io]`):
  changed to take `Options::stick_ids` (the user's Rekordbox library id
  and the stick's existing track / playlist numbers). Its own tests:
  `cargo test -p baken-export`.
- `opendj-timecode` (GPL-3.0-only, xwax's timecode decoder, from openDJ) is
  vendored in `vendor/opendj-timecode` (`KRATE-VENDORED.md`): a path
  dependency of `krate-core`, sources unchanged, outside the workspace
  (`cargo test -p opendj-timecode`). DVS: `audio::dvs` (decoder, deck rules),
  `audio::dvs_input` (capture), `deck::dvs` (driving the decks).
- Every feature lives in its own folder: `src-tauri/src/features/<name>.rs`
  and `src/lib/features/<name>/`. Today's features (library, player, sync,
  tidy, USB, backups, DVS) are all core: always built in and on (measured: they
  add ~3 MB uncompressed and do no work until used).
- Features don't import each other. They depend only on core (`$lib/api`,
  `$lib/ui.svelte`, the library feature) and plug in through hooks:
  `feature.ts` (tab, settings pages, bottom panel, `init`), and the
  library's track actions (`features/library/actions.ts`).
- Removing a feature = delete its two folders/files, its line in
  `features/index.ts` and its block in `lib.rs`.
- Only big parts become optional, as downloadable modules: cloud/server
  sync, store integrations (Bandcamp/Beatport), analysis engines and ML
  models, FFmpeg. They're separate programs, signed and checksummed (see
  ROADMAP M2).

**Frontend**
- Svelte 5 runes (`$state`, `$derived`, `$effect`), TypeScript strict.
- Backend calls go through `api.ts` files only (`src/lib/api.ts` for shared
  ones, `src/lib/features/<name>/api.ts` per feature); IPC types mirror Rust
  structs.
- Large track lists must be virtualised; never load the whole library into the DOM.
- **Counts are always current** (developer, 2026-12-10): any change to a
  library (sync, undo, restore, import, convert, tidy, edits, or one made in
  the DJ app) must update the shown song and playlist counts by itself. After
  a write, call `ctx.refreshLibraries()`; a new kind of library needs a
  `parsers::fingerprint` so changed files are read again.

**Design language (developer, 2026-11-19)**: the app must feel uniform.
- Buttons use only the shared classes in `src/lib/themes.css`: `primary`
  (the main action of a screen or panel; one per area), `secondary` (every
  other action), `danger` (deletes), `primary big` (the Apply / Shrink /
  Convert bar under a list), `compact` (headers, banners, small panels),
  `link` (inline text actions). Never restyle buttons inside a component.
- Switching between parts of one screen uses `.subnav` (themes.css).
- Warnings and confirmations use the app's own dialog (`ask` from
  `$lib/dialog.svelte`), never the system's (developer, 2026-12-10). Only the
  file and folder pickers are the system's.
- Quitting warns while work run with `track` is unfinished
  (`$lib/closeGuard.svelte`), so every write must be run through `track`.
- Tools that find things follow one flow: one main button that does the whole
  search ("Find covers", "Find tags"), an optional "Just list them", a list to
  review, then one `primary big` apply button, then Undo.
- A screen doesn't repeat its own name as a heading under the tab label.

**Long-running tasks (developer, 2026-11-19)**
- Every long-running task is stoppable from the status bar (✕): pass the
  backend's stop function to `track(text, work, stop)`; for read-only work with
  no backend stop use `trackRead` (✕ abandons the result, ignore it with
  `isCancelled`). Never abandon a write; give writes a ✕ only if the backend
  stops between items safely. Details in `src/lib/status.svelte.ts`.
- Starting a task must not move the UI, and must not take screen space: show
  progress in the status bar (`track` + `setActivityText`), not in a block
  inside the page. Keep button widths fixed when their label changes.
  Scrolling inside a panel is fine.

**Where data lives**
- OpenCrate's own data (library DB, `backups/`, `tag-backups/`, `modules/`)
  is in the data folder: the standard per-user app data folder, or the one
  the user chose (pointer file `data-location.json` in the standard folder,
  `krate_core::datadir`, applied at startup). Always get paths through
  `state::data_dir` / `backups_root` / `tag_backups_root`, never
  `app_data_dir()` directly. A chosen folder that's missing is an error
  (never fall back to the standard one: it holds an older library).

**Development data**
- `npm run tauri dev` (debug builds) keeps OpenCrate's database in the app data
  folder's `dev/` subfolder, first seeded with a copy of the installed
  app's, so dev migrations never break the installed version. The copy
  includes the cloud destination, so automatic cloud backup is off in
  debug builds unless switched on there (`cloud_auto_dev`). Backups
  (`backups/`, `tag-backups/`) stay shared. An app that finds a newer
  database schema opens an empty in-memory stand-in and shows "Please
  update OpenCrate" instead of crashing (`AppState::newer_library`).

**Startup / memory**
- Do no work at startup that isn't needed for the first screen; load lazily.
- Avoid adding dependencies (Rust or npm) without a reason; check binary size impact.

**Agents**
- If a process or series of steps can be done faster by using multiple
  agents, do so, and always use Sonnet 5 on those agents (developer,
  2026-11-19). Give each agent its own files so they don't collide, tell
  it not to commit, and check its work (build, tests) before committing.

**Git**
- Small, focused commits with imperative messages ("Add Rekordbox XML parser").
- No "Co-Authored-By" or other AI attribution lines in commit messages or
  PR descriptions.
- **`main` only changes when the developer explicitly approves it.** Every
  feature or fix gets its own branch off `main` (e.g. `metadata-lookup`),
  pushed to GitHub. Never merge into `main`, push to `main` or tag a
  release without an explicit go; ask when the work is ready. Merge with
  `--no-ff`. Test builds of a branch: Actions → Release → Run workflow,
  pick the branch.

**User manual**
- `docs/MANUAL.md` is the user manual, written for DJs trying OpenCrate (not
  developers). Every change that adds, removes or changes something a user
  sees must update it in the same branch. Describe only what's actually
  implemented; planned features go under "Not in OpenCrate yet".

**Changelog**
- `CHANGELOG.md` is the user-facing "What's new", one `## x.y.z` section
  per version (newest first), written for DJs. Add every user-visible
  change to the next version's section in the same branch. The release
  workflow copies the tagged version's section into the release notes and
  `latest.json` (the update banner's "What's new"); the app bundles the file
  for the after-update notice and Settings → About.

**Releases**
- Installers must stay under 120 MB (raised from 50 MB on 2026-12-11 so
  everything is bundled, developer; earlier limits 25 MB, 15 MB). The
  release script and workflow refuse a bigger one; big parts can still
  become downloadable modules.
- **Releases are built by GitHub Actions** (developer 2026-12-11; both repos
  are public now, so minutes are free): Actions → Release → Run workflow on
  the tag builds Apple Silicon, Intel Mac, Windows and (test only) Linux
  with beat analysis, FFmpeg and Google sign-in, publishes each platform
  to the public `WhatMeansGithub/OpenCrate-releases` repo (kept as the
  releases home: installed apps read `latest.json` there), updates
  `latest.json`, README and the website. Secrets: `RELEASES_TOKEN`,
  `TAURI_SIGNING_PRIVATE_KEY`, `OPENCRATE_GOOGLE_CLIENT_ID/SECRET`.
  `scripts/release.sh` (Apple Silicon only, on the developer's Mac) stays as
  the offline fallback; `--dry-run` builds and prepares without uploading.
- To release: bump the version in `src-tauri/tauri.conf.json`, `Cargo.toml`
  (workspace) and `package.json` (numeric, e.g. `0.2.0`), make sure
  `CHANGELOG.md` has a `## 0.2.0` section, merge to `main`, push, tag
  `v0.2.0-alpha` (alpha stage: always `-alpha`) and push the tag, then run
  the workflow on that tag (or `scripts/release.sh`). Both refuse a tag
  that doesn't match the version.
- The workflow only runs by hand; tags don't start it. During alpha each
  platform publishes as soon as it is built; at beta, releases go back to
  all-at-once (ROADMAP "Release stages").
- Self-updates: `tauri-plugin-updater` reads `latest.json` from the
  downloads repo's `main` branch (written by the workflow's publish job,
  only after a release is public). Update packages are signed with the key
  in the secret `TAURI_SIGNING_PRIVATE_KEY` (kept at
  `~/.tauri/krate-updater.key` on the developer's Mac, never in the repo);
  the public key is in `tauri.conf.json`. Losing the key means installed
  copies can't update any more. OpenCrate never restarts itself or installs
  while busy (`src/lib/updates.svelte.ts`).

## Open decisions


- Playback: HTML `<audio>` via Tauri's asset protocol vs. a Rust audio engine.
- How the FFmpeg sidecar is fetched per platform at build time (and licence: prefer an LGPL build).
