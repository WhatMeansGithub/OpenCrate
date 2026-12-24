# OpenCrate Roadmap

OpenCrate is a cross-platform (macOS + Windows) DJ library manager: Tauri v2, Rust
core (`krate-core`), SvelteKit + TypeScript UI, SQLite. Goal: a fast,
lightweight one-stop shop for DJs that manages every DJ app's library from one
place. Licence: GPL-3.0.

CLAUDE.md holds the architecture, safety rules and conventions; this file holds
**what's done and what's next**. Keep both up to date. Status reflects `main`
on 2026-12-24: release **0.1.33-alpha** (see "Status and handoff" below). Krate is now called
**OpenCrate** (code names such as `krate-core` stay); the GitHub repos are
`WhatMeansGithub/OpenCrate` and `WhatMeansGithub/OpenCrate-releases` (old
names redirect).

Legend: `[x]` done · `[~]` partly done · `[ ]` not started

## Non-negotiable principles

1. **Never corrupt a user's library or music.** Backup before every write,
   refuse to write while the DJ app is running, verify after writing, restore
   must work.
1. **Stay fast and small.** Startup speed and library navigation are OpenCrate's
   selling points. Installer budget: 50 MB (25 MB until 2026-11-19, 15 MB until 2026-10-25, raised while the
   analysis module is bundled), enforced in CI.
3. **Modular by design.** Every feature lives in its own folder (Rust core
   and UI) and registers itself, so it can be changed or removed without
   touching the rest. Small features are core and always on (measured: all
   of today's features add ~3 MB and do no work until used). **Only big
   parts are optional, as on-demand modules**: cloud/server sync, store
   integrations (Bandcamp/Beatport), analysis engines and ML models,
   fingerprinting, FFmpeg, rclone. Separate programs downloaded on first
   use, signature and checksum verified, removable in Settings, and OpenCrate
   works without them.
4. **Never silently drop data.** Anything that doesn't translate between apps
   stays in OpenCrate's model and the user sees a warning.
5. **Check licences before adding a dependency.** OpenCrate is GPL-3.0, so GPL and
   AGPL-3.0 components are compatible; still flag anything unclear.

---

## Module tiers

Which features live where, to keep the core small (principle 3):

- **Built into the core:** library reading, writing and sync for every supported
  app, including two-way and automatic sync (M4, M6b); playlists, tags and smart playlists; player and waveforms (Symphonia);
  backups and restore; Tidy; relinking and metadata duplicate finding; rename by
  template; USB export in both Rekordbox stick formats (OneLibrary and Device Library),
  incremental sync, checks and preference profiles; inbox
  folder; play history; tracklist export.
- **Core features whose heavy part is a module (downloaded on first use):**
  file conversion (FFmpeg); analysis: BPM, key, beatgrid, energy, auto cues,
  loudness and fake lossless detection (analysis engine); audio fingerprinting
  for duplicates and relinking; online tag and artwork lookup (cache).
- **Optional extras (off by default, turned on in Settings):** Bandcamp /
  Beatport downloads; cloud and multi-computer sync and cloud backup (incl.
  rclone if used); stem export (ML models); next-track suggestions; controller
  support and set recording; streaming tracks to players over the network
  (PRO DJ LINK / StagelinQ). Phone companion is a separate app.

The module system (M2) must exist before M3 (analysis) and M5 (conversion).

---

## Done (0.1.0 – 0.1.5)

**Libraries and sync**
- [x] Rekordbox XML parser; Rekordbox `master.db` import via `rbox`; Engine DJ import
- [x] Rekordbox USB export reading: OneLibrary (`parsers/rekordbox_usb.rs`) and the Device Library (`parsers/rekordbox_pdb.rs`, see M6)
- [x] OpenCrate's own library DB with migrations; separate dev database; "Please update OpenCrate" on newer schema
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
- [x] Smart fixes checklist (mojibake, entities, promo text, URLs, characters, track numbers, artist split, mix parentheses, remixer, casing, spacing, broken dates) with preview, stop, stop-and-undo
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
- [x] Edit hot cues, memory cues and beatgrids in OpenCrate (saved in OpenCrate, with undo)
- [x] Audio output health check: the player says when the output doesn't start or stops
- [x] macOS Tahoe fixes: waveform canvases pinned (no layout feedback), saved waveform style applied at startup, decks start at normal tempo

**UI and app**
- [x] Virtualised track table; resizable / reorderable columns; collapsible sidebar; album art column; track list size
- [x] Themes (dark, light, gray, high contrast, Winamp); settings sidebar
- [x] Release workflow: macOS (Apple Silicon + Intel) and Windows installers into public `OpenCrate-releases`, ad-hoc macOS signing
- [x] Signed self-updater (auto / notify / off); What's new banners; user manual and changelog

---

## Release stages

**Alpha (now, tags `vX.Y.Z-alpha`):** for the developer and a few testers.
Each platform is published as soon as its build finishes.

**Beta** starts when OpenCrate can be someone's everyday library tool between
Rekordbox and Engine DJ without known ways to lose data:
- M1 done: cues, memory cues, loops and beatgrids round-trip both ways
  (OpenCrate ↔ Engine DJ ↔ Rekordbox, including Rekordbox's analysis files)
- M2 done: restore round-trip test, log file for bug reports, CSP, size budget
- M4 done: playlist editing, the two-way sync groundwork (sync baseline,
  track identity, conflict rules, lossy round-trips, undo a sync) and
  Engine DJ → Rekordbox sync
- M6's USB parts done and tested on real players (Devices, Rekordbox USB
  export in both formats, stick format check, Engine stick sync)
- Not required for beta: analysis (M3), conversion (M5), automatic sync
  (M6b), more apps (M9), cloud (M10)

**When beta starts (checklist):**
- [ ] Release workflow back to publishing once all builds are in (revert
      the per-platform publishing in `.github/workflows/release.yml`; keep
      the updater's "not ready yet" handling, it does no harm)
- [ ] Tags become `vX.Y.Z-beta`; release notes' alpha warning reworded
- [ ] Code signing (Apple Developer ID, Windows) so testers don't need
      "Open Anyway" (moved up from M11)
- [ ] A short "known limitations" section in the manual

## Status and handoff (2026-12-24: 0.1.33, sidebar order)

**0.1.33-alpha** (merged into `main` and tagged; built by Actions → Release) contains one fix:

- **Converted songs couldn't be added to playlists** (`fix-converted-song-keys`). OpenCrate's own songs are looked up by `source_track_id` = `path_key(location)`. Converting (`own_switch_files`), its undo and re-pointing a duplicate changed `location` but not the key, so adding, removing and reordering in playlists silently did nothing (the add still reported success). `own::refresh_keys` now runs after each of those, after a snapshot restore and on every open (which repairs existing rows; no schema migration). On the developer's library it repaired 60 songs.

**Built after the release, not merged** (`reorder-sidebar-libraries`, for 0.1.34): drag libraries in the sidebar into any order. Kept in the window's `localStorage` (`krate-library-order`, by kind and path: `features/library/order.ts`); the top library is selected at startup. Stick libraries stay under Devices. Not tried by hand yet.

### Open
- **Duplicate entries:** 63 files are still listed twice in the developer's library: an old entry with the outdated key (in no playlist) beside a newer one (in the playlists). The stale key is very likely why they were added a second time (the open question from the 0.1.30 handoff). The old entries need merging or removing.
- An add to a playlist that matches no song still reports "Added to playlist".
- `auto-cues-sections` is unmerged and its changelog section is also numbered 0.1.33: renumber it when it is merged.

## Status and handoff (2026-11-20, evening: 0.1.30)

**Released 0.1.30-alpha** (Apple Silicon only, `scripts/release.sh`). Everything below is on `main`. The Traktor import (`traktor-import`, other chat) is **not** in it.

### Built this session (branches merged with `--no-ff`)
- **Fake lossless** (`fake-lossless`, `health-sound-standard`): `audio::spectrum` (cliff detector, `ALGORITHM` version), always part of Tidy → Files → Health (no checkbox), results cached in `sound_checks` (migration 21, keyed by path + size + mtime + algorithm). `examples/lossless_check.rs` prints verdicts for files.
- **Tidy layout**: the ten tabs became a side list (`CleanupView.svelte` `GROUPS`: Tags = Smart fixes, Genres & artists, Find tags online; Files = Health, Duplicates, Moved files, Artwork; USB stick), each tool with a hint line; width draggable (pull tab, 140-360 px, `localStorage` `krate-tidy-tools-width`, double-click resets to 240). Genres and Artists are one part with a field switch. The internal `tab` ids are unchanged.
- **In step = simpler Tidy**: `libraries_in_step` (sync push + pull + mirror on) plus both write targets on hides the library choice and "Changes go to" boxes.
- **Duplicate list entries fixed** (`fix-duplicate-scan-entries`): artwork and tag lookup scans dedupe by `path_key` (`state::one_per_file`); a file listed twice crashed Svelte's keyed list (`each_key_duplicate`). *Why* OpenCrate's library lists some files twice (seen with PioneerDJ "Imported from Device") is still not known.
- **First-run setup** (`first-run-setup`, `setup-polish`): `SetupWizard.svelte`; steps contributed by features through `FeatureUI.setupSteps` (sync: libraries, tidy: safety, analysis, convert) plus core Theme and Track list size steps. Shown only when `setup_needed` (no `setup_done` setting and every source is an empty OpenCrate library); `setup_finish` stores it; Settings → General → *Run setup again*. Fixed body height, centred text, larger explanations, row-size preview (`RowPreview.svelte`, shared with Settings).
- **Match OS theme**: theme value `system` (`theme.ts` resolves it with `prefers-color-scheme` and follows changes; `data-theme` on the page is always a real theme). `ThemePicker.svelte` shared by Settings and setup.
- **Controls follow the theme** (`theme-controls`, after 0.1.30): `accent-color` on `:root` for sliders; checkboxes and radios are drawn in `themes.css` (`:where()` rules, tick in `--accent-text`) because the system tick is always white; filled buttons and selected toggles use the token `--accent-solid` (+ `-border`, `-hover`: the accent mixed 72% into `--bg`, "muted solid", chosen from six samples by the developer): `button.primary`, Player preferences' device / choice buttons, the menu editor's selected item, Engine panel cells, deck toggles / kill buttons / grid Done, stick export's big button and the page's banner button. Progress bars, badges, deck letters and focus / hover highlights keep the full `--accent`. New filled buttons should use the token. Button text is the system font at regular weight (400), 13 px (12 compact, 14 big), padding 7 × 14: bold and 14 px looked chunky (developer's choice from samples). Light accents (Winamp gold, custom) were the case to check.
- **One dropdown everywhere**: `SelectMenus.svelte` (mounted in `+page.svelte`) intercepts clicks / Space / Enter on every plain `<select>` and opens `ContextMenu` below it (control width, current choice ticked), then sets the value and fires `input` + `change`; screens keep using `<select>`. `ContextMenu` gained `checked` / `minWidth` and z-index 300 (above dialogs).

### Not verified / open
- Not seen by hand: a real fresh install showing setup by itself (needs an empty data folder), dropdowns in every screen (arrow keys don't move through the menu yet), the resize drag on Windows.
- Fresh installs still start on the Dark theme (developer may prefer Match OS theme as the default).
- Settings → General → *DJ libraries* is only text unless libraries were dismissed; proposed: hide it then.
- Duplicate entries in OpenCrate's library: find the cause (above).
- Older open items (Rekordbox collection removal gated, `cue_types` in Rekordbox writers, hardware checks) are unchanged, see the M3c handoff below.

### Next (developer's interest)
Traktor import (other chat, branch `traktor-import`), auto cues at phrase starts (M3, on `analysis::structure`), fingerprinting (`rusty-chromaprint` + AcoustID, M7), the M8 "on import" settings, Rekordbox My Tags writer, energy / loudness.

## Status and handoff (2026-11-20, M3c; released in 0.1.30)

**On `main`, not released (versions still 0.1.29; `## 0.1.30` in CHANGELOG has it all):** custom tags + comment column + smart playlists, Tidy → Duplicate files (OpenCrate, Engine DJ, Rekordbox playlists), smart-polish, and **M3c preferences** (branch `preferences-m3c`). M3b is done (developer, 2026-11-20); M3c is done in code, see below.

### M3c, built and merged
- Settings fields in `src-tauri/src/features/settings.rs` (`CHOICES`, `SAMPLE_RATES`, ...) and `src/lib/api.ts`: `bpm_range`, `key_notation`, `sample_rate`, `buffer_size`, `output_channels`, `track_start`, `sync_mode`, `sync_button`, `quantize` (default now "1" = nearest beat, as the decks always did), `time_format`, `waveform_zoom`, `cue_types`.
- Analysis: BPM folding (`analysis/grid.rs`), `src/lib/keyNotation.ts` (display only), Find missing keys (`analysis_find_keys`).
- Audio: `Engine::start(output, OutputSettings)` with fallback + notice, channel-pair routing, `audio_output_options`.
- Playback: track start, Bar/Beat/Tempo sync (`SyncMode`), sync button, quantize steps, static/dynamic time, waveform zoom, deck cue list filtered by `cue_types`.
- Library: Settings → Library page; `CueSelection::keeps` used by Sync to Engine DJ.
- Deck EQ now shows bands low to high (display only).

### Not verified / open
- Developer tried the app and says it works; not tried on real hardware: multi-channel interfaces, accepted buffer sizes (CoreAudio/WASAPI), Bar sync on real tracks, key search and BPM folding on a real library (analysis module not installed on the dev machine).
- Rekordbox writers ignore `cue_types` (needs a decision on semantics). Bar-mode sync and "shift" sync button only take effect at the next sync/play.
- From the duplicates handoff: Rekordbox collection removal (4b) still gated by `COLLECTION_REMOVAL_VERIFIED = false` until a before/after `master.db` from Rekordbox's own removal; Undo refusal case and Rekordbox write on the live library untested.
- [x] Released as 0.1.30-alpha (2026-11-20, see the handoff above).

### Next
Still open: M3 analysis (energy/loudness, auto cues; fake lossless done), M8 "on import" settings (no inbox), M9 more DJ apps (Traktor first: NML is XML, `quick-xml` already used), M10 cloud sync (report the approach first), M7 health round two, M6/M6b leftovers, Rekordbox My Tags writer and tag sync group.

---

## Status and handoff (2026-11-19, night: 0.1.29)

**Released: 0.1.29-alpha** (Apple Silicon, `scripts/release.sh`). `main` holds everything below. Supersedes the evening handoff's "Next" list.

### Built since the evening handoff (all on `main`)

- **Tidy → Moved files** (`krate-core/src/relocate.rs`, `src-tauri/src/features/relocate.rs`, `src/lib/features/tidy/MovedFiles.svelte`): pick search folders, find songs whose file moved, rate matches Certain / Probable / Ambiguous (size, duration within 1 s, name), repoint OpenCrate, Rekordbox and Engine with the M5 switch writers (`convert::switch_run`), undoable. The shared switch helpers moved to `src-tauri/src/switching.rs` (features don't import each other).
- **Moved copies linked automatically** in `sync::identity::link` (exactly one known song fits); ambiguous ones stay suggestions.
- **Loops come back from Engine** in two-way sync (`sync::reverse::loops_back`, `REVERSIBLE` now includes Loops).
- **New playlist from selection** (track menu → Add to playlist ▸), through the window event `krate:new-playlist` to the Sidebar's name dialog.
- **Name dialog** is a centred modal; corners across the UI are squarer (3 px controls, 4 px panels), main tabs and `.subnav` kept their old rounding.
- Test: lossy targets aren't read back as changes.

### Not verified / open

- Hand-tested by the developer: `ui-fixes`, Moved files, New playlist from selection (works). Not tested: a Moved files apply against live Rekordbox/Engine libraries beyond one try; loops back into a real Rekordbox library (only copies and fixtures).
- Auto-update mystery still open: which OpenCrate copy does the developer launch? (`/Applications` is 0.1.25; the build folder copy rebuilt by `release.sh` probably explains it.)
- M4 leftovers: the 9th-hot-cue / memory-cue test, a rating edit made in Rekordbox itself vs `update_ratings`, whether the UI offers Engine's own library as a stick-sync source, fingerprint matching (M7).

### Next: custom tags and smart playlists (M4, own branch, e.g. `custom-tags`)

Start with a **short design doc** (`docs/design/custom-tags.md`) and wait for the developer's approval before coding, as with two-way sync.

What exists today:
- Tracks have genre, comment, musical key, etc. in the model (`model::Track`); no custom tags or smart playlists of our own.
- Rekordbox: `master.db` has My Tags (`djmdMyTag`, `djmdSongMyTag`) and smart playlists (`djmdPlaylist.SmartList`, rules evaluated by `vendor/rbox/src/masterdb/smart_list.rs`); the reader turns a smart playlist into a normal playlist via rbox (`parsers/rekordbox_db.rs` near `PlaylistType::SmartList`). We write neither.
- Engine DJ: has a `Smartlist` table (`convert/engine_schema/m.sql`); no My Tags equivalent found yet (check on a real library).
- OpenCrate's own library has its own SQLite DB (`library/migrations.rs`), the place for tags of our own.

Questions for the design:
1. Where tags live: OpenCrate's own DB first (one tag set across libraries), then mirrored into Rekordbox My Tags (writer needed: `djmdMyTag` / `djmdSongMyTag`, same safety as the playlist writer) and, if possible, Engine; or read Rekordbox My Tags in as the starting point.
2. Smart playlist rules: fields (tags, BPM range, key, energy/rating, date added/last played, genre, comment), AND/OR groups, evaluated live inside OpenCrate (never stored as a static copy), shown in the sidebar as a playlist type; optional write-out as a normal playlist or Rekordbox smart list.
3. Two-way sync: tags are a new field group next to Tags, Rating, Cues, Loops, Grid (baselines, `sync::merge`, `REVERSIBLE`).
4. UI: tag chips in the track table and edit dialog, a tag picker in the track menu, a rule editor dialog (use the shared button classes and `.subnav`; every long task stoppable from the status bar).
5. Manual and changelog in the same branch.

## Status and handoff (2026-11-19, evening)

**Released: 0.1.27-alpha and 0.1.28-alpha** (Apple Silicon only, `scripts/release.sh`). **`main` is ahead of the last release** with branch `ui-fixes` merged (`136a5dc`, `--no-ff`, on the developer's go); its `CHANGELOG.md` section `## 0.1.29` is written but the versions are still 0.1.28 and nothing is tagged. The 0.1.27 branch `file-conversion` is merged too.

### Built since the 0.1.26 handoff

- **M5 file conversion** (`crates/krate-core/src/audio/ffmpeg.rs`, `convert/{relink,rekordbox_relink,engine_relink,switch_run,scan}.rs`, `library/own_relink.rs`, `src-tauri/src/features/convert.rs`, `src/lib/features/convert/`): FFmpeg 9.0.2 static LGPL bundled as a Tauri sidecar (`scripts/fetch-ffmpeg.sh`, mirror in `OpenCrate-releases` release `ffmpeg-9.0.2-3`; installer budget raised to 50 MB, DMG 33.5 MB). Formats FLAC, WAV, AIFF, ALAC, AAC, MP3. **Never upconverts** (`ffmpeg::check`): lossless to anything keeps bit depth, lossy only to lossy at no higher bit rate. Originals are never touched. After converting, OpenCrate, Rekordbox `master.db` and Engine DJ are **switched** to the new file (backup first, app-running check, integrity check; cues/loops/grids/ratings/playlists kept; Engine MP3 offsets recomputed) and **undoable** (`switch-sets/`).
- UX: track menu "Convert to <default format>" runs at once (status-bar progress + Cancel); Settings → Convert (default format, switch libraries, **convert new songs automatically** when added: `add_music` converts before analysis, `auto_convert` in `features/library.rs`); Convert tab scans the library or ticked playlists (collapsible folder tree, folders start collapsed) and converts what fits.
- **Status bar cancel for every task** (`src/lib/status.svelte.ts`): `track(text, work, stop)` and `trackRead` (read-only, ✕ abandons the result, `isCancelled`). Progress is shown only in the status bar (no inline bars).
- **Tabs stay mounted** once opened (`+page.svelte`, `visited`), so a task keeps its state while another tab is open.
- **Uniform design language** (rules in CLAUDE.md "Design language"): shared button classes in `src/lib/themes.css` (`primary`, `secondary`, `danger`, `big`, `compact`), `.subnav` for parts of a screen, one-step "Find covers" / "Find tags" (Tidy → Artwork has sub-tabs Missing / Shrink / Undo).
- **App icon** (branches `app-icon` and `app-icon-choice`, merged on the developer's go): a vinyl record (O) plus DJ headphones (C). The bundled icon is on a white-glow tile (`branding/icon-headphones.svg`; `branding/icon.svg` is an unused tonearm variant). Regenerate the bundled icons with `npx tauri icon branding/icon-headphones.svg`, then delete the `android/`, `ios/` and `64x64.png` it also writes, and copy `32x32.png` to `static/favicon.png`.
  - **Choosable icons** (Settings → Appearance → App icon: the preview opens a dialog with all 27 backgrounds): `scripts/make-app-icons.py` holds the list (id, name, gradient) and generates `src-tauri/app-icons/<id>.png` (512 px, embedded, +1.1 MB), `static/app-icons/<id>.png` (128 px previews), `src-tauri/src/app_icon_data.rs` and `src/lib/appIcons.ts`; add a colour there and rerun. Setting `app_icon` ("default" = bundled). `src-tauri/src/app_icon.rs` applies it at start and on change: macOS Dock via `NSApplication setApplicationIconImage:` (objc2, nil restores the bundle icon), other platforms `window.set_icon` (tauri feature `image-png`). Only the running app's Dock/taskbar icon changes, never the one in Finder/Explorer.
  - Not verified: the Windows path (never run); the look in a release build.
- Bug fixes: Convert scan result was cleared by its own effect (fixed in 0.1.28); Settings rows without a checkbox (Analysis, Convert) now use `.field`.

### Not verified / open

- **`ui-fixes` has not been hand-tested** (only `npm run check`): button sizes in headers/banners, the Artwork sub-tabs, the status-bar ✕ on each task, tabs staying alive, layout not moving.
- Not hand-tested: the auto-convert on add; the Rekordbox/Engine switch on the **live** libraries (only copies and synthetic data); cue timing on converted MP3s on real players; whether Rekordbox accepts a switched library (ANLZ untouched, `djmdContent.Length` not updated); the Windows and Intel FFmpeg builds (pinned in the fetch script, unchecked). Cancel stops only between songs. Outbox payloads may still hold old file locations.
- **"The app auto-updates instead of asking" (developer, unresolved):** setting is `notify` in both databases and the code only downloads in `auto`. `/Applications/OpenCrate.app` is still 0.1.25; a copy at `target/aarch64-apple-darwin/release/bundle/macos/OpenCrate.app` (rebuilt in place by every `release.sh`) was running as 0.1.28 and is the likely explanation. Asked the developer which copy they open; no answer yet.
- Still pending from before: the 0.1.26/0.1.25 hand tests listed in the previous handoff below.
- Left inconsistent on purpose: Stick export footer buttons (own style), `.link` buttons (about 15 local copies), Sync/Backups repeat their name as a heading; Player and Settings screens were not reviewed for the button rules.

### Gotchas

- Svelte 5: an `$effect` that reads `busy` (a `$derived`) re-runs when it changes; read it with `untrack` if the effect must not fire (this wiped the scan result). A function named `state` shadows `$state`.
- `.settings-content .option` is a two-column grid (checkbox + text); a row without a checkbox must use `.field`.
- Svelte scoped styles beat the global button classes: don't define `.primary` etc. inside a component.
- `scripts/release.sh` needs a clean, pushed `main` and the tag on HEAD; it runs `npm ci` (stop the dev app first) and rebuilds the app inside `target/`.
- User-level agents (trial, 2026-11-19): `~/.claude/agents/Explore.md` and `claude-code-guide.md` use Haiku; delete them to go back to the built-in ones. `general-purpose` is built in (override with a file of the same name, or `CLAUDE_CODE_SUBAGENT_MODEL`).

### Next

1. Hand-test `ui-fixes` and the auto-convert; then merge-ready: bump to 0.1.29, tag `v0.1.29-alpha`, `scripts/release.sh`.
2. Resolve the auto-update question with the developer.
3. Convert on a real library copy end to end (Rekordbox + Engine), cue timing on MP3s; check the Windows and Intel FFmpeg builds.
4. Then the 2026-11-19 (morning) list below and the roadmap.

## Status and handoff (2026-11-19, morning: 0.1.26)

**Version 0.1.26-alpha**: branch `metadata-lookup` (about 35 commits) merged into `main` with `--no-ff` on the developer's go, then released with `scripts/release.sh` (see the end of this section for how the release went). `docs/MANUAL.md` and `CHANGELOG.md` (`## 0.1.26`) are up to date. The previous handoff (0.1.25, push/pull, "keep everything in step") is on branch `handoff-2026-11-18`; the developer's feedback on that is still pending.

### Built in 0.1.26

- **Tidy → Artwork** (`ArtworkView.svelte`, `src-tauri/src/features/artwork.rs`, core `lookup/`, `cleanup/artwork_apply.rs`, `audio/artwork_write.rs`): find tracks without an embedded cover, look up online, review (virtualised list, Maybe first, sort, preview panel, "Search for…" per track), apply (Stop button), undo; "Add artwork found online without asking" (setting, exact matches only). Writes the cover into the audio file (tags+artwork backup, byte-exact undo) and Engine's `AlbumArt`; **Rekordbox's art is not written** (Reload Tag; "Save playlist for Rekordbox").
- **Cover sources** in order, each stage only without an Exact so far: this computer (album folder picture, same-album tracks, Rekordbox/Engine own covers), iTunes, Deezer, Discogs (user token in Settings, never logged), MusicBrainz+CAA. On by default: this computer, iTunes, Deezer (setting `art_sources_on`). 4 tracks at once, per-service limiters, per-source results shown and logged. The developer's test: MusicBrainz is slower but found 10 covers where the default sources found 7.
- **Shrink artwork**: only ticks covers that get smaller or that players can't show; shows space saved and how many become playable everywhere.
- **Tag lookup** (Tidy tab, `features/tags.rs`, core `lookup/tags.rs`, `TagLookupView.svelte`): fills album, year, label, genre from iTunes, Discogs, MusicBrainz; fill-empty by default, never clears, never touches title/artist; MusicBrainz gives the recording's original year and the track's own album; applies through the existing `cleanup_apply` (so backups and undo work).
- **Tidy on OpenCrate's own library** on every tab (`source: None`; `own_parsed` has all fields; `own_apply_field_changes`; change sets carry `own_library` so undo restores OpenCrate's rows too). Default choice on every tab, DJ-app libraries still selectable.
- **Health check** runs on all cores (`krate_core::parallel`).
- **Backups tab**: sizes, delete library backups / undo records (confirmation), keep newest N; Tidy and artwork prune old Engine/Rekordbox backups (`BACKUPS_TO_KEEP` 20).
- **Analysis**: "Songs analysed at once", default/max from the machine (`krate_core::hardware`: fast cores + memory, cross-platform via `sysinfo`; each worker ~0.8 GB; on a base M5 4 workers ≈ 2x, 8 slower than 1). Dev tool: `examples/analysis_workers.rs`.
- Tidy header compact with tabs first; 4 px accent action buttons.

### Not tested by hand / known limits

- The newest parts have only had automated tests, no hand test: the Tag lookup tab, Tidy applying on OpenCrate's library (files + Engine + Rekordbox + OpenCrate rows) and its undo, multi-worker analysis inside the app (only the benchmark tool), Windows (hardware detection and everything else; Windows and Intel Macs are not built anyway), Deezer/Discogs under real load, the Rekordbox art index (manual ignored test only).
- Local cover sources filled only 1 of 168 art-less tracks on the developer's library; the online sources do the work.
- Rekordbox: whether Reload Tag *replaces* an existing cover is unknown (it fills an empty one).
- `push_pending_to_rekordbox` still takes a `SourceSpec`, so "Write into Rekordbox now" is offered only for a DJ-app Rekordbox library.
- Installed 0.1.25 crashed once (SIGSEGV, tokio worker, seconds after "remote library: started") while a dev app ran too; not reproduced; the developer said to leave it. Check `~/Library/Logs/DiagnosticReports` if it happens again.

### Gotchas

- `npm run tauri dev` restarts the app on every Rust change (looks like a crash). The dev app uses a copy of the installed settings but the **live libraries**; its startup sync can write to them (backed up first). `npm ci` (in the release script) deletes `node_modules`: stop the dev app first.
- Never script `rm -rf` on `~/Library/Pioneer/rekordbox` in test steps (a re-run deleted the real library on 2026-11-18; recovered from a copy made beforehand).
- `Settings` derives `Debug`: secrets go in the `Secret` wrapper.
- Opening a WAL-mode `master.db` copy "read-only" with a throwaway tool can leave an empty `-wal` and a `-shm` file beside it, which makes `rekordbox_db_fixtures` fail ("-wal file created"). Delete 0-byte side files from the `test-libraries` copy (never from a real library).
- CLAUDE.md (developer, 2026-11-19): when a job can be done faster with several agents, use them, always Sonnet 5, each with its own files, no commits by agents.

### Next, in the developer's order of interest

1. **Hand-test 0.1.26's new parts** (Tag lookup on a few tracks, Tidy on the OpenCrate library incl. Undo from Backups, analysis with 2 workers) and fix what turns up.
2. The 0.1.25 feedback still pending (push/pull, Rekordbox sync, stick export).
3. Smaller follow-ups: per-theme borders for the action buttons, "Write into Rekordbox now" for the OpenCrate source, a Stop for Tag lookup apply, labels from more sources, AcoustID (needs a Chromaprint module), writing Rekordbox's own artwork database (only after an experiment on a copy).
4. Then the roadmap below in order (M1-M4 leftovers, M5 conversion, M6 sticks/devices, ...).

## Status and handoff (2026-10-27)

**Released:** 0.1.20-alpha (2026-10-27; Apple Silicon only, built locally
with `scripts/release.sh`). `main` is at the release: version files say
0.1.20, `CHANGELOG.md` has its section. Open items:

- Step 7 of "Track data versions" (item 5): Check USB stick cleans up
  duplicate copies of songs (TEILE STICK has up to four copies of 76
  songs); check whether OpenCrate's own export creates them.
- A way to confirm the "not for certain" song matches (listed in the
  import result, never applied; about 35 per library on the developer's).
- Choosing track **info** versions (they are kept and listed only).
- The friend's Rekordbox 7 import crash: still needs their `krate.log`
  (`~/Library/Logs/app.krate.desktop/krate.log`, the "crash:" line).
- Import into Rekordbox's / Engine DJ's databases (new track rows;
  riskiest; copies only, preview first).
- **Next big job (agreed 2026-10-27): OpenCrate as master, kept in step
  with Rekordbox** (M3b). First step: the takeover.
- Parked: player-settings backups visible in Backups (branch
  `player-settings-backups`); Windows Engine profile path untested.

### Built in 0.1.20 (released): manual import from local libraries

Agreed and built 2026-10-27: Rekordbox / Engine DJ on this computer → OpenCrate, by
hand, add-only, in the same Sync → Libraries menu (OpenCrate as a *To*),
with several libraries at once (every one's data kept as versions; which
one songs use follows the Settings defaults, like the stick import) and an
option for Rekordbox's own sampler files (on by default). Songs are
referenced where their files are (never copied). Built:
`library::own_import` (`own_import_preview`, `import_into_own`),
`capture_versions_with(Fill)`, `choose_origin_for`, commands
`own_import_preview/apply`, SyncView. Checked on copies of the developer's
libraries (Rekordbox: 849 songs, 54 new; Engine: all already there). Two-way
sync with OpenCrate comes later. Notes: Rekordbox's Sampler presets are in
its collection, so a full import brings them in as songs (maybe exclude).

### Built in 0.1.19 (released)

Stick import and versions, see `CHANGELOG.md` and item 5 / 5a / 5b above:
audio from sticks copied to the import folder; separate OneLibrary and
Device Library sources (with the write-ahead log read); songs matched by
content (`songs`: same place, size give or take 16 KB, artist + title +
length); a song keeps every library's cues, grid and info (`library::versions`,
migration 13) with defaults in Settings, a Cues/Grid column (RB / EDJ / OC),
a per-song and a batch picker, merge duplicate songs (`library::merge`), and
Import from stick reading all of a stick's libraries at once
(`convert::stick_combine`), keeping versions and filling empty tempo / key /
previews.

- **The beat analysis module is bundled inside the app** (installer
  ~22 MB; budget 25 MB; developer 2026-10-25: it stays bundled, the
  modular system is for bigger, optional parts): `scripts/release.sh`
  builds `krate-beats`, stages it with the model from
  `test-libraries/bench/beat_this_small0.onnx` in git-ignored
  `src-tauri/resources/beat-analysis/`, and `src-tauri/tauri.bundle.conf.json`
  adds it to the bundle; the app finds it through `resource_dir()` after the
  installed module. The GitHub Actions build doesn't bundle it (no model
  there), so Intel / Windows builds have no analysis until Actions are back.

### Built in 0.1.18 (released)

- **Players tab redesign + Engine DJ profiles** (`prefs::engine`,
  `features/prefs.rs`, `EnginePanel.svelte`, `PlayersTab.svelte`): the tab
  shows **This computer** and each plugged-in stick as buttons (laptop /
  USB icons), then Rekordbox | Engine DJ. Engine: a stick opens **its own
  profile** (`Engine Library/user.profile`); the Profile menu lists Engine's
  named profiles (computer: `<Name>.profile` in `UserProfiles/`) and
  picking one **puts it on the stick at once** (backup first); settings
  are edited and saved to the stick's own copy; "Save as profile" stores
  it on the computer; under This computer the named profiles and the
  sticks' profiles are editable. Labels / pages / options from Engine's
  window (`META`), sliders (Nudge Sensitivity, Track End Warning), deck
  colour grid + wheel (`PALETTE`). Look: OpenCrate's own by default, Engine's
  as Settings → Appearance → Engine DJ profile settings
  (`engine_profile_style`). Developer-tested on TEST Profile and the
  stick 2026-10-25; Engine reads the changes. `tests/stick_export.rs`
  checks exports leave `user.profile` alone.

- **Stick export no longer leaves tracks out** (`convert::stick`:
  `generate_analysis: true` in the baken options): a track whose Rekordbox
  analysis is missing or doesn't match OpenCrate's grid (the exporter
  matches by file name, first beat ±2 ms and tempo to 0.01 BPM) gets its
  ANLZ files made from the audio and the grid. Cause of the 8 left-out
  tracks: grids OpenCrate refitted (`variable-tempo-grids`) and two files
  of one name ("Empire State"). Tested on a scratch folder and on the
  developer's stick: 796 / 796 tracks.
- **List waveforms for Rekordbox sticks** (`rekordbox_usb::stick_previews`,
  `rekordbox_db::previews` shared with the master.db reader; reads each
  track's `.DAT` / `.EXT` from `PIONEER/USBANLZ`; ~1.3 s cold for 796
  tracks). **Migration 12** clears `sources.fingerprint` again: a source
  whose files didn't change is not re-read, so a new reader needs this.
- **Settings → Analysis** (`features/analysis.rs`, own commands and a
  settings page in the analysis feature folder): *Analyse tracks
  automatically* (default on) and *Wait for the power adapter* (default
  off). Tracks the user picks with Analyze (`ASKED` set) ignore both. A
  60 s poll in `analysis::start` restarts a run that waited for power.
  The ✕ stop button leaves everything unanalysed ("stopped by you").
- **Players tab** (`features/prefs.rs`, `krate_core::prefs`,
  `src/lib/features/prefs/`):
  - **Rekordbox My Settings** (`prefs::rekordbox`): the four
    `*SETTING.DAT` files (`MYSETTING`, `MYSETTING2`, `DJMMYSETTING`,
    `DEVSETTING`) of a stick's `PIONEER/` folder, 46 settings, edited as
    single bytes with the CRC16-XMODEM footer recomputed (DJMMYSETTING's
    covers the whole file; the others the body). The table of settings is
    **generated** from `vendor/rbox/src/settings.rs` by
    `scripts/gen-rekordbox-settings.py` (`prefs/rekordbox_schema.rs`).
    Real files rewrite byte for byte identical. Rekordbox's own copy
    lives in `~/Library/Application Support/Pioneer/rekordbox6/` (rbox's
    `settings_root`; Windows `%APPDATA%\Pioneer\rekordbox6`): the tab can
    edit it too (Rekordbox closed), and **Keep Rekordbox's own settings the
    same** (default on, DB key `prefs_sync_rekordbox`) copies a saved
    stick's values there so Rekordbox doesn't ask "update My Settings on
    the device?". A stick that differs from Rekordbox's offers "Use
    Rekordbox's settings". Reset to Rekordbox's defaults, copy from another
    stick, create missing files. Backups in `backups/player-settings/`.
  - **Stick menus** (`prefs::library_menus`): Category, Sort, Column
    (default right column) and Color names, written to **both** stick
    formats together (`exportLibrary.db` via rbox's `OneLibrary`,
    snapshot copy incl. the `-wal`; `export.pdb` tables 0x11 / 0x12 / 0x06
    patched in place). Refuses when Rekordbox is open or when the pdb's
    menu table ids don't match the db (it is what Rekordbox leaves after
    its own category edit, see Known bugs). Tests need a real stick's
    files: `KRATE_STICK_FIXTURE=<dir with PIONEER/rekordbox/>`.
  - Verified by the developer 2026-10-25: a colour rename saved from
    OpenCrate (both formats), Rekordbox opens the stick, no crash.

### What was built in 0.1.17 (session 2026-10-25)

- **Remove tracks from the OpenCrate library** (`own_remove_tracks`; ⌫ or
  right-click, asks first, files never touched).
- **Key detection** (`analysis::key`, a port of libKeyFinder 2.2.8; same
  keys as the C++ library on 584 tracks, ~59 % agree with Rekordbox /
  Engine; errors are fifths and major-as-minor; ideas for more in M3).
  Filled only where a track has no key.
- **List waveforms:** OpenCrate tracks get a preview from analysis
  (`audio::waveform::Preview`: heights + three bands); settings for place
  (behind title / own column), Blue / Tri-band / RGB, full / half
  (`MiniWave.svelte`, `waveformColors.ts`). DB migration 11 adds
  `waveform_bands` and clears `sources.fingerprint` (DJ libraries
  re-import once). Tracks analysed earlier need right-click → Analyze once.
- **⌘A / Ctrl+A selects every track in the list** (loads all pages);
  the app no longer text-selects (`user-select: none`, inputs excepted);
  selected rows have a separator line and alternating tint; right-click
  actions get all selected tracks (`TrackAction.run(trackId, trackIds)`),
  so Analyze runs on the whole selection; drop line cleared when a drag
  leaves a row.
- **Stop button for background analysis** (✕, fixed at the left of the
  status bar; `analysis_stop`, `Library::own_skip_pending` marks the rest
  "stopped by you" so it isn't re-queued until Analyze).
- Roadmap: Engine-DJ-style preferences (M3c).

### Built earlier (all on `main`)

- **Drag and drop, pointer based** (`src/lib/drag.svelte.ts`:
  `dragSource` / `dropZone` / `dragScroll` actions): every drag inside the
  window (tracks onto playlists and decks, playlist moves, playlist row
  reorder, column headers) uses pointer events with a ghost label, edge
  auto-scroll and Esc to cancel. HTML5 drag and drop is gone, so Tauri's
  native file drop (`dragDropEnabled: true`) can stay on: files / folders
  from Finder land on the OpenCrate playlist or library row under the
  pointer (`data-oc-drop` on sidebar rows, `+page.svelte`), else the open
  OpenCrate playlist, else the library. **The native drop position is in
  page pixels on macOS (measured), device pixels assumed on Windows
  (untested).**
- **Tracks from Rekordbox / Engine DJ into an OpenCrate playlist:**
  `own::adopt` copies the track's details (not cues / grids) into the
  OpenCrate library first; before, they were dropped silently.
- **Beat grid fit** (`analysis::grid::fit`): also seeds from a quarter,
  half and three quarters into the track and keeps the line most beats
  sit on (a messy intro had given 142.3 instead of 137 BPM). 793-track
  benchmark vs Rekordbox, grid step only: exact tempo 86.8 → 96.2 %,
  beats F 0.854 → 0.920, downbeats F 0.629 → 0.692.

- **OpenCrate library** (`SourceKind::OpenCrate`, serde name `opencrate`):
  always in the sidebar, + / right-click menus like the others, add files /
  folder / folder as playlist (pickers; also straight into a playlist),
  playlists kept in OpenCrate's own database (`library::own`).
- **Where the data lives** (Settings → General): data folder with a pointer
  file (`krate_core::datadir`), copy + verify + switch at next start.
- **Analysis** (`krate_core::analysis`, feature `analysis`): tracks in the
  OpenCrate library are analysed in the background (tempo, one straight
  grid, bar starts) with the Beat This! model (ONNX, `tract`) in a separate
  program `krate-beats` (module id `beat-analysis`; in dev it's found at
  `target/release/krate-beats` + `test-libraries/bench/beat_this_small0.onnx`:
  `cargo build --release -p krate-beats`). Status bar progress, right-click
  **Analyze**. Pipeline: decode → mel → model → `grid::fit` (robust straight
  line, `snap_tempo` rounds to whole BPM if the beats stay within 25 ms) →
  offsets (−5 ms general, +27 ms for LAME/Lavc MP3s) → `onsets::shift_ms`
  (slides a grid 25+ ms off the audio's onsets) → bar start = model downbeat
  votes + `structure::phase_scores` → the grid carried back to 0.
  Benchmark: `cargo run --release -p krate-core --example analysis_bench`
  (see M3). On 150 random tracks vs Rekordbox: downbeat F 0.645 → 0.704.
- **Player:** loading a track now always lands on its cue (a stale engine
  reading used to put the playhead back at 0).

**Next steps:**
1. **Engine DJ profile follow-ups:** the 2 / 4 Deck Consoles colour keys
   (assumed `PlayerColor1..2` / `1..4`; needs Engine screenshots of those
   devices), the Track End Warning slider's range (assumed 0-90 s),
   Nudge Sensitivity's finer steps on the player (the file may store more
   than Min..Max), "Rekordbox's profiles" equivalent (Rekordbox has no named
   profiles; decide what they would be), the Windows profile folder
   (`%APPDATA%\AIR Music Technology\EnginePrime\UserProfiles`, untested),
   layout tweaks (developer: later). The profile that vanished once is
   probably Engine DJ's own drive handling (our exports don't touch it).
1b. **Player-settings backups** (see Known bugs: invisible in the Backups
   tab, Rekordbox ones filed under `PIONEER`): branch
   `player-settings-backups`. Worth doing before more settings writers.
2. **OpenCrate's own preference profiles** (developer: "create preference
   files in OC"): keep named sets of Rekordbox My Settings / Engine
   profile values in the data folder and apply one to a stick; "save this
   stick's settings as a profile".
3. Old-format default right column (not found in `export.pdb`; the new
   format has it as `sort.is_selected_as_sub_column`), a repair button for
   a stick whose old-format menu tables Rekordbox damaged (rebuild the
   table rows from the new-format database), and "Check for the Sync
   Manager files" (see Known bugs).
4. Tracks from other libraries into OpenCrate with the keep / ask /
   re-analyse choice and popup (see M3b), then outputs: USB stick → Engine
   DJ → Rekordbox (last, riskiest). (Stick export from Rekordbox's library
   now includes every track.)
5. A hand-checked reference for the benchmark (developer 2026-10-25: yes; Claude makes an OpenCrate playlist of analysed tracks for the developer to check against the same playlist in Rekordbox): a Rekordbox playlist of grids
   the developer verified (the benchmark only measures agreement with
   Rekordbox, which is itself off the audio's onsets by tens of ms on some
   tracks, e.g. Oko Tek – Futuro).
5. **Track data versions + stick import, step by step** (design: CLAUDE.md
   "Track data versions and stick import", agreed 2026-10-26):
   1. [x] Songs matched by content (size + length, else artist + title +
      length; title alone only as an "unsure" hint), shared by import,
      merge and the stick check: `krate_core::songs` (`SongIndex::find`
      says how sure, `duplicates()` groups copies, `same_audio` compares
      the audio bytes without tags). The stick import already uses it.
   2. [x] Versions in the database: every cue/loop/grid/info version per song
      with where it came from; the chosen one per kind; migration.
      Built: migration 13 (`track_versions`, `version_choice`),
      `library::versions` (`capture_versions` matches a library's tracks to
      OpenCrate's songs, stores only sure matches, keeps older versions;
      Engine positions are moved onto OpenCrate's (Rekordbox) timeline, MP3s
      whose start can't be read are refused and reported; `set_version_choice`,
      `chosen_version`). The player uses a chosen cue/grid version; with no
      choice nothing changes. Nothing calls `capture_versions` yet (step 4).
   3. [x] Default settings (cues, grids, merge), each with "none / OpenCrate":
      Settings → General (`versions_cues/grid/place/merge`,
      `library::versions::VersionDefaults`). Applied after an import only
      to songs without a choice; the merge default is stored for step 5.
   4. [x] Import from stick, reworked: all libraries ticked, combined playlist
      tree with badges, songs summary with duplicate warning, preview.
      Built: `convert::stick_combine` (libraries joined by content),
      `stick_import_overview` / `_preview` / `_versions` commands; songs a
      library here already has are used in place (`local_copies_of`), not
      copied; title-only matches no longer join a playlist. Stick Rekordbox
      libraries now read cues, loops and grids from their analysis files.
      Checked on TEILE STICK (824 + 824 + 811 tracks → 745 songs, 76 held
      more than once; Engine → Rekordbox timeline: beats agree to 0.0 ms
      for 95% of 745 songs, `tests/stick_combine_real.rs`). Not yet tried by
      the developer in the UI.
   5. [x] Merge-duplicates action: `library::merge` (`own_duplicates`,
      `merge_own_duplicates`; the kept track takes over playlist places,
      versions, choices, edits, own cues/grid, tempo/key/previews; files are
      never touched), dialog from the track right-click menu; the merge
      default (Settings) says whose cues/grid the merged song uses. The
      developer's library had no duplicates left when tried (a made one on a
      copy merged cleanly, integrity ok).
   6. [x] Per-song version picker: right-click → Cues & grid versions…
      (`library::versions::song_versions`, `versions_choose`; player edits
      come first, choosing a library's version asks and forgets them).
      Track info versions are listed only (choosing info comes later).
   7. Later: Check USB stick cleans up duplicate copies (TEILE STICK has
      four identical copies of some songs from repeated exports; check
      whether OpenCrate's own export makes them).
5a. **A stick's two Rekordbox databases are separate sources** (branch
   `stick-import-files`): `SourceKind::RekordboxUsb` = OneLibrary,
   `RekordboxUsbLegacy` = `export.pdb` ("Device Library"), listed apart in
   the sidebar and the import picker like Rekordbox does (`usb::Stick`
   gained `onelibrary` / `legacy`). Old DB rows of kind `rekordbox_usb`
   re-read themselves (fingerprint) as OneLibrary only.
5b. **Stick audio is copied** (branch `stick-import-files`, 2026-10-26, not
   merged): adding tracks from a stick to an OpenCrate playlist copies the
   files into the import folder (`import_folder` setting, default
   Music/OpenCrate; `audio::import::copy_into`, `Library::device_only_locations`,
   `bring_in_from_devices` in `features/library.rs`). Developer's rule: only
   stick audio is copied; local files stay where they are unless the user
   asks (an explicit "copy to import folder" action isn't built yet).
   Sync → Import from stick can target OpenCrate's own library
   (`import_plan(.., bring_in: true)`, `Library::own_parsed`): playlists +
   audio copied. Tested on the stick-database fixture
   (`tests/stick_import_own.rs`, `KRATE_STICK=<root>` to also copy audio);
   the app flow isn't tried with a real stick yet.
   **Still to do for the same complaint:** the same import with Rekordbox /
   Engine DJ as the target needs writing new track rows into their
   databases (riskiest; to be tried against Rekordbox 7 once installed);
   the crash report from a friend's Rekordbox 7 import (need their
   `krate.log`; maybe switch the release build to unwind + per-track catch,
   and keep an unstripped build per release for symbolication).
6. Foreign-stick import with tracks (agreed, not started; developer 2026-10-25: an import only ever adds to playlists that already exist on the computer and never removes any); clean up old branches when the developer agrees.
7. (Low priority, developer 2026-10-25: has no such tracks.) Analysis on tracks whose tempo isn't constant (see the open issue
   below: needs audio evidence, not just the model's beats), and the
   low-priority "Check now" update bug.
8. M4 follow-ups after Add to playlist: "New playlist from selection", ratings for several selected tracks from the stars, lossy round-trips in the sync baseline.
9. M3c: BPM range and key notation. Next release (0.1.19): bump the
   versions, tag `v0.1.19-alpha`, `scripts/release.sh`, only on the
   developer's go.

### Known bugs and open issues

**Rekordbox 7.2.19 findings (developer's machine, 2026-10-26):** its
`master.db` has only *new* tables (cloud export / shared playlists / song
requests), the existing ones our writer touches are unchanged, DB version
still 6000, and our reader parses it (849 tracks). Our write tests refuse
to run while Rekordbox is open: rerun `tests/rekordbox_write_fixtures.rs`
(`KRATE_MASTER_DB` = a copy) with it closed. Reading its stick
exposed a bug of ours, **fixed**: `rekordbox_usb::parse` copied only
`exportLibrary.db`, not its `-wal` (Rekordbox 7 leaves its newest changes
there), so OpenCrate saw 821 tracks where Rekordbox showed 824 (and old
playlists). With the log copied both formats read 824 tracks. Two
playlists (a 14-track "TrollKauk 3" next to the 16-track "TrollKauk 3 " that
both formats have, and a root "Progressive House" of 14 tracks) are only in
OneLibrary; the developer made them on another laptop, so they are
stick-only playlists (the case Import from stick is for), not in `export.pdb`; confirmed in
Rekordbox's own Device Library vs OneLibrary trees (2026-10-26): Rekordbox 7
itself left them out of the old format, so older players (CDJ-2000NXS2...)
won't see them. Not ours to fix; an idea: "Check USB stick" could warn
when the two formats' playlists differ. The `*.sync` files in
`PIONEER/rekordbox/` are Rekordbox's Sync Manager settings (XML,
`AutomaticSync="1"`, `DBID` = the library id as a signed 32-bit number);
with automatic sync on, deleting a playlist in Rekordbox deletes it on the
stick too.

Keep this list current: add what the developer reports, move fixes to
"To test", and drop them once confirmed (the release is in `CHANGELOG.md`).

**Player-settings backups are invisible (parked 2026-10-25):**
`prefs::backup` copies the files into `backups/player-settings/<name>/`
but writes no `manifest.json`, so the Backups tab (which lists only
folders with one) never shows them and they can't be restored there. Also
Rekordbox My Settings backups of a stick are filed under `PIONEER`, not the
stick's name. Fix: name by stick, add a manifest + a "player settings"
backup target with restore (safety backup first), use it for the Engine
profile too. Branch `player-settings-backups`.

**To test (fixed in `main`):**

| Issue | Fix | How to check |
|---|---|---|
| Rekordbox crashed editing / exporting to a stick OpenCrate wrote, and re-copied tracks as "-1" files | User's DBID (3294055595) and real Rekordbox track ids on the stick, numbers kept between exports. Cause: baken's fixed library id 3933607398 and counted ids | Fresh OpenCrate export to TEILE STICK, then edit / export to it in Rekordbox: no crash, no new "-1" copies |
| Duplicate tracks in Engine DJ on the stick (Engine analysed everything twice) | Engine stick export reuses rows Engine already has | SC6000: no duplicates, cues correct after Sync → Libraries and an Engine export |
| Player sync jumped to 181 BPM; grid drift after moving beat 1 | Median beat length | Sync "6 Kolfax" / "2 Call For Noise" and "These are the beats and watching you" |
| Player edits saving themselves | `autosave-edits` | Edit cues / grid with Rekordbox closed, and open (saved when it closes) |
| Covers in Engine DJ desktop | Written as on sticks; Engine 4 desktop rows have no image data, so it may keep its own covers elsewhere | A synced track in Engine DJ desktop. **SC6000 confirmed 2026-10-24** |
| Repair broken dates | `tidy-fix-year` | Tidy → Smart fixes on the Rekordbox library: one track (Blaze – Lovelee Dae (Original), year 25 → 2017); apply, check Rekordbox and the cover after the next Engine sync |
| "Playlists show empty" on a stick | Not reproduced | Recheck |
| Doubled red downbeats, wrong bars on variable-tempo grids ("2 Call For Noise") | Branch `variable-tempo-grids`: Rekordbox's per-beat tempo in dynamic grids doesn't match the beat spacing; markers now follow the beats (`rekordbox_db::beats_to_markers`, a new marker where beats leave a straight line by > 1.5 ms), XML tempos fitted to the next marker (`model::fit_marker_tempos`), and a beat within ¼ beat of the next marker isn't drawn / written. All 805 grids of the developer's library rebuilt with every beat number right; the 4 variable ones within 1.5 ms | Player on "2 Call For Noise" after re-importing Rekordbox; the next sync rewrites those 4 tracks' Engine grids |
| Steady grids drifted up to 26 ms by the end of the track (Rekordbox's tempo is rounded to 0.01 BPM) | Same branch, developer's go 2026-10-24: a steady grid whose stored tempo puts any beat > 2 ms off gets its tempo from the first and last beat (`STEADY_MS`). Measured on the library: 180 of 801 refitted, worst 26.5 → 1.95 ms, the other 621 unchanged | Next sync rewrites ~180 Engine grids once (backed up); check a long track's last bars in Engine DJ / SC6000 |
| Playlist removals didn't reach Engine DJ, adds didn't sync | Branch `primary-library-default` (developer's go 2026-10-24): never chosen → Rekordbox's library is primary when Engine DJ's is there too (`Library::primary_library`, used by every edit path); "None" stays none | Remove / add tracks in a Rekordbox playlist in OpenCrate with Engine DJ closed: both change. Removals made in Rekordbox itself still need Rewrite (Merge never removes) |
| Drag and drop inside the window broken on macOS; Finder drops ignored | `pointer-drag`: pointer-based drags (`drag.svelte.ts`), native file drop on, drop position in page pixels on macOS. Developer confirmed on macOS 2026-10-25 | Windows: Finder-style drops of files onto a playlist row (the position scale there is an assumption); tracks onto playlists / decks, playlist and column moves |
| Tracks dragged from Rekordbox / Engine DJ onto an OpenCrate playlist vanished | `drag-from-other-libraries` (`own::adopt`) | Drag a Rekordbox track onto an OpenCrate playlist: it appears, also after a restart |
| App froze when adding music in the installed 0.1.15 (analysis worker restarting itself without a module) | `fix-analysis-loop` (0.1.16) | Install 0.1.16, add files / folders: the app stays responsive and tracks get tempo and grid in the background |
| Removing tracks from the OpenCrate library | `delete-oc-tracks` (developer confirmed 2026-10-25) | Select tracks, ⌫ or right-click → Remove from library: asks, tracks leave playlists, files stay |
| Key detection for OpenCrate tracks | `key-detection`: libKeyFinder port, same keys as the C++ library on 584 tracks; ~59 % agree with Rekordbox / Engine | Right-click → Analyze on a track without a key: Key column fills; a tag's key is kept |
| Track list waveforms | `own-waveform`, `list-waveform-options` (developer confirmed 2026-10-25) | Settings → Appearance: place, colours, shape; OpenCrate tracks get a waveform after Analyze |
| Select all, selected-row look, Analyze on a selection, stop button | `select-all-tracks` (developer confirmed 2026-10-25) | ⌘A in a playlist; right-click → Analyze with several selected; ✕ in the status bar while analysing. Windows: Ctrl+A untested |
| Stick export left 8 tracks out ("does not match the XML's beat grid") | `stick-generate-analysis` (merged, unreleased) | Sync → USB stick preview: 0 left out; after an export, the 8 tracks (10 Rising Love, 2 Call For Noise, Empire State ×2, Day By Day, Spooky, Clearly Rushing, Ocean Eyes) on the stick have grid and waveform in Rekordbox / a CDJ |
| Rekordbox sticks showed no waveform in OpenCrate's list | Previews read from the stick's ANLZ files (migration 12) | Developer confirmed 2026-10-25 |
| Settings → Analysis (auto on/off, wait for power) | `analysis-switch` (developer confirmed 2026-10-25) | Also: pull the power cable with "wait for the power adapter" on |
| Players tab: My Settings, menus | `player-preferences` | Developer confirmed a colour rename + a pad brightness change on TEILE STICK. Untested: on a real CDJ / SC6000, "Keep Rekordbox's own settings the same" making Rekordbox's "update My Settings on the device?" dialog go away (not confirmed), Windows path of Rekordbox's own settings |
| Wrong tempo from analysis on tracks with a messy intro (Laguna Deepcast Tool 142.3 vs 137) | `analysis::grid::fit` seeds from several places | Right-click → Analyze on that track: 137.0 |

**Open:**

| Issue | Notes |
|---|---|
| **Rekordbox 6.8.7's own category editing corrupts a stick** (Rekordbox → Preferences → device → Category: adding GENRE to the active list) | Reproduced twice 2026-10-25 on TEILE STICK, Rekordbox then says "Device library is corrupted. Delete the device library?" (answer No). In `export.pdb` table 17 (categories) it zeroes the category-id field of some rows, sets FOLDER's position to 0, and appends a GENRE row with position 1; the new-format database keeps a complete, consistent copy. The very first stick backup (Oct 21, Rekordbox's own export, before OpenCrate wrote to the stick) already had a mangled table 17, so it is probably Rekordbox, not OpenCrate. The Players tab edits the same menus safely (both formats) and refuses a stick in that state. Not decided: a repair button (rebuild table 17 / 18 from the new-format db), and whether to mirror the menus into Rekordbox's own `master.db` (`djmdCategory` / `djmdSort` / `djmdColor`; developer: stick only for now) |
| Rekordbox graphics crash (`LevelMeter::drawMetalTextures`, 6.8.7) | Seen 2026-10-22 and 18:48 2026-10-25 with no stick involved: Rekordbox's own bug |
| Stick crashed Rekordbox while it ran Sync Manager's auto-sync (2026-10-25 18:19) | `PIONEER/rekordbox/playlists3.sync` / `playlists3Plus.sync` listed 5 playlists deleted in Rekordbox; Rekordbox crashed in its "removing tracks" progress window. The two files were moved off the stick (copies in `/private/tmp/.../teile-stick-2026-10-25/`), so Sync Manager no longer auto-syncs that stick. OpenCrate's stick export doesn't touch these files; a warning (or update) is open |
| macOS leaves `._` AppleDouble files when files are copied onto the exFAT stick (`cp`, even `cat >`) | Seen in `PIONEER/rekordbox/` after restoring files by hand: delete them (Tidy → USB stick check does). OpenCrate's own writes don't create them |
| The stick's Engine `user.profile` vanished once (2026-10-25) | Cause unknown; OpenCrate's code never touches `user.profile`. The developer re-wrote it from the SC6000 |
| Tracks analysed before this version need right-click → Analyze once for key and list waveform | Not auto-requeued |
| Analysis grid drifts on tracks whose tempo isn't constant ("Saeed & Palash – Watching You", 10 min, MP3 and AIFF) | Reported 2026-10-25. Investigated, **not fixed**. Measured with the track's own sub-bass kicks (python, scipy): against a constant 130.12 BPM grid (Rekordbox's) the kicks slide by up to ±200 ms and come back by the end, so no straight grid fits: OpenCrate's 129.99 is right at the start and drifts, and Rekordbox's constant grid drifts too. The model's beats follow the audio, so the fit isn't at fault; one straight line can't follow it. A variable-tempo grid was tried (numbered beats, marker every 4 bars, local fit) and **dropped**: the model's local tempo wanders by more than 0.3 % on 325 of the 791 benchmark tracks, nearly all steady, so a grid built from the model's beats alone would fit noise. A usable trigger needs audio evidence: measure the kick phase against the straight grid in ~30 s windows (low-passed onset envelope, as in `analysis::onsets`) and only build markers where it drifts by more than ~40 ms with a clear kick; then take the marker times from those kick phases. Meanwhile edit the grid in the player |
| **Low priority:** "Check now" (Settings → updates) doesn't find a new release while the app stays open; after restarting the app it does | Reported 2026-10-25 (0.1.15 → 0.1.16). Not looked into. Guesses to check: the updater feed `latest.json` is read from `raw.githubusercontent.com`, which caches for about 5 minutes; or the check keeps its first answer until restart (`src/lib/updates.svelte.ts`, `tauri-plugin-updater`) |
| Engine export failed on another stick ("different Engine library") | Need the exact error text or the stick |
| Old "-1" duplicates on TEILE STICK | From Rekordbox's crashed export: 55 "-1" tracks in the stick's Engine library, 50 in playlists; 40 originals in no playlist. Wasted space only. Needs stick cleanup (M6), keeping files Engine's stick library points at |
| Two tracks on TEILE STICK have an empty title | Seen 2026-10-24, not looked into |
| Import from a foreign stick: only 2 of 70, and those don't show | By design for now (only links tracks the computer has); decision 2 |
| Engine DJ re-analyses tracks OpenCrate syncs | No Engine waveforms / analysis written; decision 3 |
| Engine DJ's own export copies the music a second time | Developer chose to keep that for now |
| Downbeat two beats after the cue on "Starbeam (Interplanetary Criminal Remix)", one beat on "2 Clicks" | Not a reading error: Rekordbox's own ANLZ says the first beat is beat 3 (PQTZ checked 2026-10-24). Red downbeats since 0.1.14 just make it visible. Fix per track with GRID → set downbeat at the cue |

**Decisions waiting for the developer:**
1. **Engine DJ analysis / OpenCrate as the analyser** (M3): write Engine's waveform / analysis data so it doesn't re-analyse; the developer wants OpenCrate to analyse tracks itself (needed for adding tracks straight into OpenCrate) and sync the results to Rekordbox and Engine DJ. Discussed 2026-10-24, plan to be agreed

**Decided 2026-10-24:**
- Rekordbox is the primary library by default (branch `primary-library-default`)
- Importing a foreign stick with its tracks: yes, as proposed (copy the files, add them to Rekordbox / Engine DJ, "keep my player preferences or take the stick's", copies in e.g. `Music/OpenCrate Imports/<stick>`). Not started
- Sizes stay in GB as macOS shows them (1 GB = 10⁹ bytes; Engine DJ's "GB" are GiB)
- Steady grids fitted to Rekordbox's beats when they drift (branch `variable-tempo-grids`)

**Explained, not bugs:** 100+ GB missing on the stick = deleted `Engine
Library` folders in its `.Trashes` (emptying the Trash freed them). The
stick's damaged database ("V··Kost") came from Rekordbox's crashed export
on 2026-10-22 and was rewritten by OpenCrate's export on 2026-10-24.

**Facts learned (keep):**
- Rekordbox's computer-side My Settings are the same four `*SETTING.DAT` files as a stick's, in `~/Library/Application Support/Pioneer/rekordbox6/` (Windows `%APPDATA%\Pioneer\rekordbox6`), not in `master.db`; stick files and Rekordbox's own are compared by Rekordbox when a stick connects ("Do you want to update My Settings on the device?")
- A stick's browse menus exist twice: new format `exportLibrary.db` tables `category` / `sort` / `color` / `menuItem` (`sort.is_selected_as_sub_column` = default right column) and old format `export.pdb` table 17 (categories), 18 (sorts), 6 (colours, one page of 8 variable-length rows), 16 (column names). Old rows: category `[menu id, category id, code | 0x100 if hidden (| 0x200 for Matching), position]`, sort `[menu id, sort id, 1 if hidden else position << 8, 0]` (u16s). Positions count only active rows. `baken-export`'s `pdb::fixed` has the defaults. Row index at a page's end: groups of 16 offsets (u16, reverse order) + presence flags + 2 bytes, 0x24 per group; page header: rows at 0x18 (u8), free size 0x1c, used size 0x1e
- `exportLibrary.db` on a stick is SQLCipher in WAL mode: Rekordbox leaves `-wal` / `-shm` files while a stick is mounted; read a copy of all three (OpenCrate's `rekordbox_usb::parse` copies only the main file; fine while Rekordbox has merged the log, a latent staleness risk otherwise)
- Engine DJ's *Drive Preferences / user profile* are saved on the stick: `Engine Library/user.profile`, JSON
- Engine DJ's `pdbImportKey` is the import run's counter (`Information.lastRekordBoxLibraryImportReadCounter`), not the Rekordbox track id. Engine DJ (desktop and SC6000) imports a stick's Rekordbox export into the stick's Engine library by itself
- Engine DJ writes its tags into files it copies (a few hundred bytes bigger); a library holding a song twice gets "(2)" / "-1" copies
- Engine stick covers: `AlbumArt(hash = sha1(png), albumArt = 256×256 PNG)`; Engine 4 desktop rows have no image data
- The developer's TEILE STICK was first exported by another Rekordbox library (DBID 943190969); their library is 3294055595
- Tidy's 2026-10-18 runs changed comment / artist / title / album / remixer / label tags in ~580 files: why the first OC stick export recopied most music (artist/album renames moved files on the stick, leaving ~90 orphans)
- rbox is back online (0.2.0, 2026-10-21, pins `libsqlite3-sys =0.38` like our patch). Compared 2026-10-24: switching needs only two import paths (`masterdb::enums` / `one_library::enums::PlaylistType`) and `From` impls for the sub-crate errors, and all tests pass, but `rbox-core` pulls `image` with every default codec (rav1e etc.): +1 MB binary (+0.4 MB compressed), and none of its fixes affect Krate's read-only use. **Decision: stay on vendored 0.1.8**; switch if upstream limits `image` to jpeg/png
- lofty rejects a whole file when one date frame doesn't parse as a timestamp (e.g. TYER "25-08-2017"); `Relaxed` parsing skips the frame. lofty's `Id3v2Tag::set_date` stores TDRC as a text frame, which its ID3v2.3 writer drops: write a `TimestampFrame` instead (`audio::tags::set_id3_year`)
- Rekordbox stores "no year" as `ReleaseYear = 0` (never NULL); Engine DJ as NULL
- The developer's TEILE STICK (2026-10-24): Engine DB intact, 797 tracks, 49 playlists, every file present, 642 tracks with covers (the rest have none in their files)

## Next, in priority order

### M1 — Finish what's in progress
- [x] Save cues and beatgrids edited in OpenCrate to Engine DJ (preview, backup, Engine closed, integrity check; hot cues replace Engine's, memory cues stay in OpenCrate, loops untouched)
- [x] Saving edits lives in Sync → Cue & grid edits: every edited track with its status in the chosen Engine library (local or USB), tick which to save; the deck's EDITED menu links there
- [x] Save cues to Rekordbox `master.db` (`djmdCue`): rows reused / inserted / marked deleted, `CueUpdated`, change counter, read-back check; colours as their Rekordbox number (nearest Rekordbox colour if not exact); Cloud Library Sync noted in the preview. Confirmed in Rekordbox and on a USB export 2026-10-20
- [x] Save beatgrids to Rekordbox (ANLZ): as Rekordbox 7 does on a grid edit (observed on "1 Luna Bay", fixture `test-libraries/rekordbox-grid-edit`): PQTZ rewritten, PQT2 in `.EXT` emptied to its header, `contentFile` Hash (MD5) / Size, `AnalysisUpdated` + files; ANLZ files backed up with the database (`anlz.json`) and restored with it. Rewrite verified byte-identical to Rekordbox's
- [x] USB export of OpenCrate's cues and their colours, checked 2026-10-20 with a Rekordbox 7 export ("test" playlist on the developer's stick): Rekordbox keeps no cues in its local ANLZ files (PCOB/PCO2 empty for all 815 tracks of the test library) and builds the stick's from `master.db`, so a track whose cues OpenCrate saved arrives with every hot cue at the same position, with no ANLZ cue writing needed. The stick's PCO2 entries confirmed the colour number → RGB of all 16 hot cue colours plus orange (`PLAYER_CUE_COLORS`); OpenCrate's palette now uses exact Rekordbox colours and other colours are saved as the nearest one (before, unknown colours became green)
- [x] Rename cues (CUES list: name, colour, delete, go to every cue and saved loop)
- [x] Startup: offer DJ libraries found on this computer that aren't in OpenCrate yet (banner: add / not now / don't ask again; ignored list in Settings → General); new apps join through `apps::all`. Imported libraries also refresh when OpenCrate's window gets focus
- [x] Tidy: changes whose library value changed since the preview are left out and listed
- [x] Track list: Format, Bitrate and Label columns; right-click the column headers to show or hide columns
- [x] Loops in the player: loop in / out, reloop / exit, auto beat loops (1/4 to 32 beats, quantized), halve / double; show and call the library's saved loops (Rekordbox hot cue and memory loops, Engine's 8 loop slots); set, delete and recolour saved loops (saved in OpenCrate with undo, like cues); save them in Sync → Cue & grid edits (Engine: loops replace Engine's; Rekordbox: with the cue writer)
- [x] Detect Rekordbox Cloud Library Sync before writing cues to `master.db` and warn (Tidy too)

### M2 — Safety and foundations still missing
- [x] CI size budget: fail the release build if the installer exceeds the size budget (now 25 MB)
- [x] Feature structure: each feature in its own folder (Rust + UI), self-registering (tabs, settings pages, panels, hooks), no cross-feature imports; `commands.rs` split per feature
- [x] Module system: modules are separate programs/data; catalogue (`modules.json` in `OpenCrate-releases`: version, per-platform URL, size, SHA-256, minimum app version), signed with OpenCrate's key; download on first use, verify, install to the app data folder, remove from Settings → Modules; graceful fallback ("Download module (N MB)", `NeedsModule.svelte`) (needed before M3/M5). Publishing a module: sign the archive and `modules.json` with `tauri signer sign` (same key as updates), upload `modules.json` + `modules.json.sig` to `OpenCrate-releases`
- [x] Release workflow: each platform is published as soon as its build finishes (alpha only; revert at beta, see Release stages)
- [x] Structured logging to a file, with "Copy log" in Settings → About for bug reports
- [x] Automated restore round-trip test: back up → modify → restore → verify identical
- [x] Set a real CSP in `tauri.conf.json` (violations are logged)

### M3 — Analysis module (last blocker for replacing Rekordbox)
- [x] Benchmark (2026-10-24, `analysis::bench`, `examples/analysis_bench.rs`): the developer's Rekordbox library (copy in `test-libraries/rekordbox-db-current`: 793 grids, 584 keys) as the reference; any analyser's output as JSON lines (location, bpm, beats, downbeats, key in ms); scores tempo (exact ±0.05 / 4% / double-half), beats and downbeats (F-measure ±70 ms, share within 10 / 20 ms, signed median offset), key (MIREX weighted), per file type. Checked with Engine DJ's library as the candidate: MP3 median offset −52.0 ms = the known 2292 samples, WAV / AIFF 0. Outputs go to `test-libraries/bench/` (git-ignored). Engine's grids there mostly came from OpenCrate's sync, so they aren't an independent analyser
- [~] Evaluate engines with the benchmark (2026-10-24, runners in `scripts/analysis/`, all 793 reference tracks):

  | | Essentia 2.1b6 | Beat This! (final0) + grid fit | stratum-dsp 1.0 |
  |---|---|---|---|
  | Tempo exact / within 4% | 64% / 88% | **88% / 97%** | (13 tracks: 0-15% / 92%) |
  | Beats F (±70 ms) | 0.55 | **0.87** | 0.31 |
  | Beats within 10 / 20 ms | 34% / 55% | 52% / 81% (AIFF 61% / 90%) | 25% / 43% |
  | Tracks half a beat off | 290 | 17 | |
  | Downbeats F | none | **0.65** | 0.15 |
  | Key exact (MIREX) | 52% (0.61), `edma` profile | none (libKeyFinder: 58.7%, 0.66) | 45% |

  - **Decision (proposed): Beat This! for beats / bars / tempo** (MIT; the smaller model, as ONNX in Rust, in the Analysis module), with `analysis::grid` on top (straight grid fit: exact tempo 5% → 88%; bar start from the downbeat votes). Essentia is AGPL (not shippable) and puts beats on the off-beat on 37% of tracks; stratum-dsp is far slower than claimed (34 min for 13 tracks here) and worse on everything
  - Timing: Beat This! puts beats a steady ~6 ms after Rekordbox (AIFF: a −6 ms correction → 72% within 10 ms, 89% within 20 ms); calibrate once on OpenCrate's decoder. The MP3 offset in the table (−18 ms) is Essentia's decoder dropping the encoder delay; OpenCrate's decoder matches Rekordbox's MP3 timeline (checked: Rekordbox beats vs detected kicks, median 0 ms for MP3)
  - Tried and dropped: moving grids onto the kick drum (low-passed energy rise, per beat or as a whole-grid search): worse, and it moves Rekordbox's own grids by −7…+27 ms. Kept in git history (commit "experimental kick-drum refinement")
  - Then added back, narrowly (`analysis::onsets`): one whole-grid slide, ±60 ms, applied only when it is 25 ms or more (a soft-attack kick sat 40 ms late on the screen: D'espia). On 60 random reference tracks it is neutral against Rekordbox (F 0.909 → 0.893, within 20 ms 77.0% → 76.6%, median offset +1.3 → −1.1 ms): Rekordbox's grids aren't on the onsets either, so the benchmark can't confirm it; judged by eye on the waveform instead. Revisit with a hand-checked reference.
  - Research (2026-10-25): Rekordbox's algorithm isn't published (Normal = steady grid, Dynamic = follows tempo; 85% of the developer's Rekordbox tempos are whole numbers). Mixxx documents the open practice: fit the longest stretch within 25 ms of a straight line, round to whole BPM (then half, thirds, twelfths) only if the beats still agree, adjust phase from detections within 25 ms; and its notes warn that real fractional tempos (139.98) get worse when forced to 140. Done from it: the robust fit (stray beats no longer tilt the tempo: 130.00 BPM came out 130.05, 100 ms adrift by the end) and the rounding with a 25 ms drift test (`grid::snap_tempo`; on 793 real tracks exact tempos 77.2% → 81.7% at ±0.005 BPM). Bar start (`analysis::structure`): the model's downbeat votes and where the sound changes (a new element enters on beat one) vote together; structure alone matched Rekordbox's bar starts 79% against the model's 75% (150 tracks), downbeat F on 150 random tracks 0.645 → 0.704. Still to do: a hand-checked reference (Rekordbox playlist of grids the developer verified), a BPM range setting, a Dynamic mode for live-played music.
  - Downbeats are the weakest part (F 0.65), partly Rekordbox's own errors: a hand-checked reference playlist (30-50 tracks with corrected grids) would measure them properly
  - **Key** (2026-10-24, `analysis_bench keys` + `scripts/analysis/keyfinder_pipe.cpp`, 584 tracks with a Rekordbox key, OpenCrate's decoder): libKeyFinder 2.2.8 (GPL-3, Mixxx's) agrees with Rekordbox on 58.7% (MIREX 0.66; a fifth apart 11%, far apart 26%), Essentia 52%. ~0.8 s per track incl. decoding. Rekordbox is no reliable key reference: on 13% of tracks libKeyFinder and Essentia agree with each other and not with Rekordbox; all three agree on 40%. **Proposed: libKeyFinder** (small, fast, GPL-compatible; ~2-3k lines of C++ on FFTW, so a Rust port on rustfft is realistic and avoids a C++ build on every platform). Measuring key accuracy properly needs another reference (store key tags in the files, or keys the developer checks by ear)
  - **Small model as ONNX in Rust** (2026-10-24; `krate-beats` module program = `tract`, spectrogram in `analysis::beats`, grid in `analysis::grid`, `analysis::analyse`; `analysis_bench analyse`): ONNX output = PyTorch within 5e-5, spectrogram = torchaudio within 2e-4. All 793 reference tracks through OpenCrate's own code (decoder → module → grid): tempo exact 86.6% / within 4% 97.2%, beats F 0.859, within 10 / 20 ms 48% / 77%, downbeats F 0.632 (the full model scored 87.5% / 96.8%, 0.872, 52% / 81%, 0.648: the small one is ~2 points behind and its beat timing a bit less exact). Model 10.6 MB, `krate-beats` 13.5 MB. Speed: ~10 core-seconds per 6 min track (tract, 1 thread per track): fine in the background, worth optimising later (f16 / quantised model, ort)
  - **MP3 timing:** with OpenCrate's decoder, MP3s whose first frame is a LAME / Lavc Xing/Info header sit ~27 ms earlier than other formats (102 of 139; the 1105-sample decoder delay), so the analyser adds `MP3_HEADER_OFFSET_MS` = +27 for them and `BEAT_OFFSET_MS` = −5 for all (the model is ~5 ms later than Rekordbox); MP3 beats within 20 ms 55% → 73%. The earlier claim that OpenCrate's decoder already matched Rekordbox for MP3s was wrong (it rested on a kick-drum comparison). Replaced 2026-12-10 by the exact per-file offset `audio::mp3::Timeline`, measured against the waveforms in the library's ANLZ files (141 MP3s): encoder `LAME` +2257 samples (the 1105 delay plus the 1152-sample header frame), `Lavc` / `Lavf` +1105, `Lame` and no header 0. The player applies the same offset when it loads and saves cues and grids. The offset goes on after the onset step (which compares with the decoded audio and had been undoing the old +27 ms): MP3 grids within 20 ms of Rekordbox 46 of 163 before, 151 of 165 after (172 MP3s, small model). Open: stick exports take their waveforms from baken-export, which also cuts the delay, so they are probably early by the same amount against the cues on those MP3s (unchecked on a player)
  - **Key port done** (2026-10-25, branch `key-detection`): `analysis::key` is a Rust port of libKeyFinder 2.2.8 (rustfft, no C++), run on the same decoded audio as the beat analysis and saved into tracks of the OpenCrate library that have no key (a tag's key is kept). `analysis_bench keys <ref> <out> builtin`: **identical keys to the C++ library on all 584 reference tracks**, so the same 58.7 % exact / MIREX 0.662 against Rekordbox; ~0.3 core-seconds per track on top of decoding. Tracks analysed before need right-click → Analyze once
  - **Key accuracy experiments** (2026-10-25; per-frame chromagrams cached with `examples/key_chroma_dump.rs`, `examples/key_explain.rs <file>` shows a track's pitch classes and best keys): Rekordbox and Engine agree on 525 of 574 tracks, a cleaner reference (82 % minor); libKeyFinder gets 59.0 % exact / 0.667 on it. Errors: fifths 58 (+5 / +7), major read as minor 75 of 91 majors. Tried, all within ±2 points: dropping bass octaves (worse, 55 %), per-frame normalising, sqrt / log, median / percentile pooling (worse), tonal-frame weighting, per-frame voting, middle of the track only, loud / quiet frames, flat octave weights, and a discriminatively learned 72-d profile (5-fold CV 61.0 %, +2). The averaged chroma of bass-heavy dance music just doesn't separate keys (e.g. Peter Napoli – Lick Your Lips V2 Master: Am / Cm / C all score 0.88; Rekordbox and Engine say Cm, libKeyFinder and OpenCrate Am). A real gain needs better features or a trained model (harmonic / percussive separation, bass-note tracking, a small CNN on this library's 525 labels with transposition augmentation), not tuning
  - Still to do: downbeats against a hand-checked reference, speed, a better key model if 59 % isn't enough
- [ ] BPM, key and beatgrid detection for tracks with no analysis, including tempo drift
- [x] OpenCrate's own list waveform for tracks in its library (from analysis, `own-waveform`; the deck waveform was always drawn from the decoded file). Still no waveform *written* for Engine / Rekordbox (decision 3)
- [ ] Energy and loudness analysis (checked 2026-11-20: not built; the only "energy" in the code is Rekordbox's three-band colour waveform, read and drawn). Lower priority than the two below
- [ ] Auto cue points at phrase starts (developer: wanted; builds on `analysis::structure`, which already finds bar starts and where the sound changes), later drops and breakdowns
- [x] Fake lossless detection (2026-11-20, branch `fake-lossless`): Tidy → Files → Health, always on (`audio::spectrum`: spectrum cliff below 19.5 kHz = likely, 19.5-20.7 = possible; FLAC / WAV / AIFF only, ALAC `.m4a` not yet). Checked on controlled LAME transcodes (128-320 kbps all found, original clean) and 70 real files (69 clean, 1 possible); ~0.16 s per file on one core. Results cached in `sound_checks` (migration 21)

### M4 — Playlist editing and two-way sync
- [~] Create, rename, reorder and delete playlists and folders inside OpenCrate. Done 2026-10-21 (reordering included: drag playlists and folders in the sidebar, drag tracks inside a playlist; `PathEdit::Move` / `MoveTracks`; Engine's list chain relinked without breaking its unique (parent, next) rule): sidebar + on hover and menus (new playlist / folder, rename, delete), drag tracks onto a playlist, Remove from playlist; path-based edits (`convert::PathEdit`) into the viewed library (`rekordbox_playlists::apply_path_edits`, `engine_dj::apply_path_edits`) and, for the primary library, the others; the open playlist is found again by path after the re-import. Several tracks at once (⌘/Ctrl- and Shift-click: remove, drag, reorder, rate) done 2026-10-21. Add to playlist ▸ in the track menu done 2026-10-24 (`ContextMenu` submenus; the viewed library's playlists, folders nested; duplicates skipped by the writers). "New playlist from selection" done 2026-11-19 (first entry of that submenu; a window event `krate:new-playlist` from `TrackTable` to the sidebar's name dialog, then `create` + `add_tracks`)
- [~] Edit star ratings in OpenCrate (click the stars in the track list, or a shortcut on the selected tracks), saved like Tidy's changes: Rekordbox `master.db` (`djmdContent.Rating`, as Rekordbox writes it), Engine DJ (`Track.rating`) and the audio file's tags (the rating frame each app reads), all backed up first; same path later for other track info (comment, genre, colour). Done 2026-10-20 (`features::library::set_ratings`): stars in the track list and 1-5 / 0 on the selected track, batched (one backup per library per batch), into the library being viewed (`master.db` via `rekordbox_db::update_ratings`, Engine via `engine_dj::update_ratings`), and into the others too when it's the **primary library** (Settings → Sync, setting `primary_library`; the developer's idea, 2026-10-20: one library, later OpenCrate itself, whose edits propagate at once; otherwise sync by hand). Still to do: file tags (POPM etc.; neither app reads ratings from files, so lower priority), several selected tracks at once, confirm `update_ratings` against a rating edit made in Rekordbox itself
- [ ] **Two-way sync groundwork.** Build this before Engine DJ → Rekordbox, so the second direction stands on it. Start with a short design (new tables, matching rules, conflict rules, where the code goes, e.g. `krate-core/src/sync/`) and wait for approval. Approved design: `docs/design/two-way-sync.md` (2026-10-20), which also covers writing OpenCrate's own edits automatically (opt-in, with M6b). Core feature, not a module; all writes still go through `backup` + `convert`.
  - [x] Change detection. Exists: `parsers::source_fingerprint` re-imports a library when its files change, and `diff.rs` compares two versions of a library (used by Backups). Missing: a **sync baseline** for each pair of libraries that sync: what each held for every linked track and playlist (tags, rating, cues, loops, beatgrid, playlist entries) right after the last sync, stored in OpenCrate's DB (new migration). A sync compares each side with the baseline (three-way): changed on one side → copy it; changed on both → conflict; in the baseline but gone now → deleted there; not in the baseline either → never was there Step 1 done 2026-10-20: baselines per library and field group (`sync::state`, table `baselines`), recorded after every Rekordbox → Engine sync from a read-back of the target. Step 2 done 2026-10-20: `sync::merge::compare` before every Rekordbox → Engine preview and sync: source-only changes are written (tags and ratings too), target-only changes kept and remembered (baseline not updated), removals passed on only with automatic sync; end-to-end fixture test `sync_memory_writes_keeps_and_asks`. OpenCrate's own edits keep their separate save path for now (into the agreed state with step 5).
  - [~] Track identity: a OpenCrate track ID linked to each library's own track ID (new table, e.g. `track_links`). Match by path first (`apps::same_path`, NFC/NFD-safe), then by file size + duration + artist/title for moved files, then by audio fingerprint when the M7 module is installed. Unsure matches are shown in the preview, never linked silently. Files converted in M5 keep their link. Update CLAUDE.md's "Sync design" ("matched across apps by file path") when this lands Step 1 done 2026-10-20 (`sync::identity`, tables `linked_tracks`, `track_links`): path matching (NFC/NFD, case) and moved-file suggestions (size + duration + artist/title, never linked silently); on the test libraries all 814 Engine tracks link to their Rekordbox tracks. Moved copies done 2026-11-19: `identity::link` links a moved file automatically when exactly one known song fits (size, duration within 1 s, artist and title, no other track fits), else it stays a suggestion; `pull_data::detect` doesn't import it as a new song. Tidy → Moved files (`relocate.rs`) searches folders and repoints libraries with the M5 switch writers. Still to do: showing suggestions in the sync preview, fingerprints (M7).
  - [x] Conflict rules: one rule per field group (tags, rating, cues, loops, beatgrid, playlist entries) in the sync settings: always from library X / newest change / merge (cues, playlist entries) / ask me. Default: ask me. The preview lists each conflict with both values, and nothing in conflict is written until the user picks. Done 2026-10-20 (`sync::merge`, Settings → Sync): per group Ask me / Newest change (per-track edit times: Rekordbox `updated_at`, Engine `lastEditTime`) / source / target / Combine (cues, loops); undecided conflicts aren't written and keep their baselines
  - [x] Lossy round-trips (done 2026-11-19: test `lossy_target_is_not_read_back_as_a_change`; baselines come from a read-back of the target, so 9 hot cues / a memory cue into Engine don't come back as changes): when a target can't hold something (memory cues in Engine DJ, hot cues beyond its slots, colours outside its palette, loop types), the writer translates down, the preview warns, and the baseline records what was actually written, so the next sync doesn't read the missing data as a deletion or a change. OpenCrate's own model keeps the full version (principle 4)
  - [x] Undo a whole sync: each sync run gets a run ID that every backup it makes carries (in the backup manifest); Backups shows the run as one entry, and "Undo this sync" restores all of its backups (each app closed) and resets the baseline to before the run. Done 2026-10-20 (`sync::runs`, migration 8): runs and their backups live in OpenCrate's DB (a backup can be shared by runs, so not in the manifest); the baselines a run replaced are kept and put back; only the newest finished run can be undone; Sync → Recent syncs (not in Backups, since features don't import each other)
  - [~] Fixture tests in `crates/krate-core/tests/` for every case (lossy target and moved file done 2026-11-19; still missing: a memory cue / 9th hot cue surviving an Engine hot-cue edit): change on one side, on both sides, deletion, never there, lossy target, moved file, undo
- [~] Sync Engine DJ → Rekordbox, on the groundwork above. Done 2026-10-20 as a **Two-way** option of the Rekordbox → Engine sync (on by default): Engine's changes since the last sync to track info (only the changed fields), ratings (new `rekordbox_db::update_ratings`, written like a track info edit), hot cues (MP3 offset converted back; Rekordbox memory cues kept) and beatgrids go into `master.db`, with its own backup; Rekordbox closed checked before anything is written (`sync::reverse`). Default conflict rule is now Newest change. Loops back done 2026-11-19 (`reverse::loops_back`: hot loop on the same pad, a memory loop stays one, Rekordbox memory loops kept; a memory loop deleted in Engine isn't deleted in Rekordbox). Still to do: new tracks into Rekordbox, year/key into Rekordbox, a check of Rekordbox's own rating edits against `update_ratings`
  - [x] **Rekordbox playlist writer** (needed for playlists into Rekordbox and for playlist editing in OpenCrate). Built 2026-10-20: `convert::rekordbox_playlists::apply_playlist_edits` (create at a position, rename, delete with contents, set tracks in order), one transaction + change counter + `masterPlaylists6.xml`, read-back check, backup restored on failure; replaying the developer's edits on the "before" copy gives the same tree, order and entries as Rekordbox's "after" copy (`playlist_writer_matches_rekordbox`). Used by two-way sync since 2026-10-20 (`sync::playlists`, migration 9: a playlist snapshot per library after each whole-library sync, undone with the run): playlists created in Engine (also in new folders), tracks added or reordered there (removals kept), and renames (same tracks, new name; the forward sync skips the old name) go into Rekordbox; changed in both keeps Rekordbox's; deletions not passed on; tracks Rekordbox lacks left out (`two_way_playlists_from_engine`). Next: playlist editing in OpenCrate. Observed 2026-10-20 on the developer's library (fixture `test-libraries/rekordbox-playlist-edit/{before,after}`: create, add 3, reorder, remove, folder + playlist inside, rename, create + delete): only `djmdPlaylist` and `djmdSongPlaylist` change, plus `localUpdateCount` (+29). `djmdPlaylist`: random 32-bit ID, UUID v4, `Attribute` 0 playlist / 1 folder, `ParentID` "root" or the parent's ID, `Seq` 1-based per parent; a new entry gets Seq 1 and its siblings move down (each moved row gets a new `rb_local_usn` and `updated_at`). `djmdSongPlaylist`: ID a UUID string, `TrackNo` 1-based, renumbered on reorder and removal (existing rows kept, `updated_at` changed). Deleted playlists and removed entries are deleted outright (no `rb_local_deleted`). Rekordbox also rewrites `masterPlaylists6.xml` next to `master.db`: one `<NODE Id=hex(ID) ParentId=hex or 0 Attribute Timestamp=ms of last change (0 = untouched) Lib_Type="0" CheckType="0"/>` per playlist, new ones appended, and **deleted playlists stay listed** with the deletion time. The file is now part of every Rekordbox backup
- [~] Sync straight onto an Engine DJ USB stick, copying the music too. Done 2026-10-21 as part of Sync → USB stick (`convert::stick::export_engine`): Rekordbox's library into the stick's Engine Library (Merge, MP3 offset, grids locked, backed up), tracks pointing at the music under /Contents (shared with the Rekordbox export, or copied when only Engine DJ is chosen). Still to do: creating an Engine Library on an empty stick (needs checking against Engine DJ), Engine DJ's own library as the source
- [ ] Custom tags and smart playlists (tags, BPM, key, energy, dates)

### M5 — File conversion module (done in 0.1.27, see the 2026-11-19 evening handoff)
- [x] FFmpeg 9.0.2 static LGPL bundled as a sidecar (not a module)
- [x] FLAC, AIFF, WAV, MP3, AAC, ALAC; never upconverts; tags and artwork kept
- [x] Paths switched in OpenCrate, Rekordbox and Engine afterwards, cues and grids kept, MP3 offset applied, undoable
- [x] Batch conversion (Convert tab) with default format; originals never removed

### M6 — USB export and devices
**Rule (developer, 2026-10-21):** syncing or exporting to a stick or
device is only ever started by hand, never by automatic sync, and it
always writes from the library on the computer (for Rekordbox its local
library, which with Cloud Library Sync also holds what the cloud brought
in; OpenCrate doesn't talk to Rekordbox's cloud itself). A stick never
changes the computer's library automatically; importing its playlists
is a separate action started by hand (developer, 2026-10-21).

Background: Rekordbox sticks come in two formats. **OneLibrary**
(`PIONEER/rekordbox/exportLibrary.db`, an SQLCipher SQLite database,
formerly Device Library Plus) is read by the CDJ-3000X, OPUS-QUAD,
OMNIS-DUO and XDJ-AZ. The older **Device Library** (`PIONEER/rekordbox/export.pdb`
plus ANLZ files in `PIONEER/USBANLZ/`) is read by the CDJ-3000, CDJ-2000NXS2
and older, XDJ-XZ and others. Rekordbox 7.2.11+ writes both on every export,
and CDJ-3000 firmware 3.30 loads OneLibrary first. djay Pro, VirtualDJ and
(announced) Traktor Pro 4 export OneLibrary; Engine DJ and Serato don't.
OpenCrate reads OneLibrary today (`parsers/rekordbox_usb.rs`), not `export.pdb`.

- [x] **First, quick fix:** read the Device Library (`export.pdb`) into the model with `rekordbox-pdb` (crates.io, MIT, no dependencies, so no clash with rbox's SQLite pin), so OpenCrate sees sticks from older Rekordbox versions now. Keep it behind OpenCrate's own reader interface so the library can be swapped after the test below. ANLZ on those sticks is read as today. Done 2026-10-20 (`parsers/rekordbox_pdb.rs`): checked on the developer's stick, where both formats list the same 785 files and the same playlists in the same order; a crash inside the crate on a damaged file becomes an error. Tracks and playlists only, like the OneLibrary reader (cues come later, from the ANLZ files)
- [ ] **Test stick-format libraries, then choose** (report to the developer before committing to one). Constraint: rbox pins `libsqlite3-sys` 0.33 (through diesel), so OpenCrate is held at rusqlite 0.35, and only one SQLite native library can be linked. Candidates:
  - **Tested 2026-10-21** (scratch project, real data): OpenCrate's database stack + forked rbox (`libsqlite3-sys` 0.38, a one-line change) + `baken-export` 4.6.1 + `rekordbox-pdb` build together with one SQLite. baken-export exported "DnB Jungle" (3 tracks) and "House" (10) from the Rekordbox XML copy: its `export.pdb` matches Rekordbox's own export of the same playlist on the developer's stick field for field (title, artist, BPM, key, length, bitrate, rate, depth, rating, colour, path, playlist order) and uses the same USBANLZ folder names; hot cues land in the right pads at the exact times; its OneLibrary (`exportLibrary.db`, its own SQLCipher page encryption, no SQLCipher library) opens with the forked rbox (tracks + playlists; cues live in the ANLZ files, as in Rekordbox's own). Gaps: cue colour numbers are guessed from XML colours (green → 0 instead of Rekordbox's 22), so OpenCrate should feed its confirmed colour table; its entry point reads `collection.xml`, so OpenCrate would build its `pdb::writer::Export` / `onelibrary::write` / ANLZ inputs from its own model instead. New dependencies: `image`, `jpeg-encoder`, `rayon`, `baken-core` (symphonia 0.6 and quick-xml 0.42 are shared), est. +1-2 MB, to be measured. rbxport (GPL-2.0+, not on crates.io) not tried, since baken-export already matches Rekordbox. **Recommendation: B + C** (fork rbox, use baken-export's writers); approved by the developer 2026-10-21. B done: rbox vendored in `vendor/rbox` (its repo is gone) with `libsqlite3-sys` 0.38, OpenCrate on rusqlite 0.40, all tests pass. Next: C, wire baken-export's writers to OpenCrate's model (OpenCrate's cue colour numbers, Engine cues through the MP3 offset rule)
  - A. Keep rbox (master.db, OneLibrary, ANLZ) + `rekordbox-pdb` for `export.pdb` read and write. Smallest change; `rekordbox-pdb` is one author, one release (July 2026), no player reports
  - B. Fork rbox (GPL-3.0 allows it) and move it to rusqlite 0.40's `libsqlite3-sys`. Check first whether diesel accepts that version (`cargo tree -i libsqlite3-sys`); if not, report instead of forcing it. Offer the change upstream as a pull request. Opens the door to C and D
  - C. `baken-export` (crates.io, MIT, `pdb`, `anlz`, `onelibrary` modules; DJs report playing its sticks on CDJ-3000, CDJ-2000NXS2, CDJ-2000NXS). Built to write a stick from Rekordbox's `collection.xml`, alongside Rekordbox rather than replacing it, so use its modules directly or adapt; needs rusqlite 0.40
  - D. rbxport's `rbl-pdb` / `rbl-anlz` / `rbl-onelibrary` (GPL-2.0-or-later, not on crates.io: pin a commit or vendor with notices). Checked against Rekordbox 7.2.11 output; needs rusqlite 0.40. Only its file-format crates, not its analysis
  - `rekordcrate` (MPL-2.0, writing unreleased) as a reading reference
  - Test: export the same playlist (cues, loops, grid, artwork, a long path, non-ASCII names) with each candidate; compare with a Rekordbox 7.2.11+ export of that playlist byte by byte (fixture in `test-libraries/`); read each result back with the others; check the installer size budget. Then the developer plays the best one or two on a CDJ-2000NXS2 / CDJ-3000 (Device Library) and a CDJ-3000X / XDJ-AZ (OneLibrary)
- [x] **Devices** in the sidebar: detect connected sticks (Rekordbox export, Engine Library) and list them under a Devices heading; browse their playlists and tracks like a library (read-only first), from whichever Rekordbox format the stick has. Done 2026-10-21: source kinds `rekordbox_usb` / `engine_usb` (`features::library::devices`, checked at once, when a drive is plugged in or out (`watch_drives`: a 1 s check of the mounted drives, ~0.03 s CPU/hour, against ~46 s/hour for reading the sticks every 2 s) and when the window comes back in front, every 30 s as a fallback, re-read when the stick's database changes), free space and eject in the sidebar; dropped from OpenCrate's database when unplugged, ejected or at quit (older versions don't know the kinds)
- [x] **Import playlists from a stick** (by hand, Sync → USB stick → Import from stick; developer 2026-10-21): `convert::stick::import_plan` matches the stick's tracks to the computer library's (file size, else artist + title, else a unique title; length within 2 s; duplicates in the library take the copy already in that playlist) and saves through `edit_playlists` (Create / AddTracks only, backup first, primary library propagation). Checked on the developer's stick: all 915 entries matched; Rekordbox's own earlier export of it: 903 matched, its 5 extra (empty) playlists placed into "Imported Playlists / VanKost". Still to do: tracks the computer doesn't have (copy from the stick and add to the library)
- [x] Export progress: the track just written, its playlists, copied or already there, transfer speed, time left, percentage (`convert::stick::StickProgress`)
- [ ] Clean up old copies on a stick (files no export references any more, e.g. after an artist rename); must keep files Engine DJ's library on the stick points at, so not baken's `prune`
- [ ] Write playlists to a stick from the sidebar (drag playlists onto the device): Engine DJ sticks via the USB sync in M4, Rekordbox sticks via the export below
- [~] Rekordbox USB export, readable by CDJs: write **both** formats with the same playlists, tracks, cues, loops, beatgrids and waveforms. OneLibrary via `rbox::one_library`; `export.pdb` + ANLZ with the library chosen in the test above. Check OpenCrate's output against a Rekordbox 7.2.11+ export of the same playlist (fixture in `test-libraries/`), as the grid writer was checked. First version 2026-10-21 (`convert::stick`, Sync → USB stick): from Rekordbox's library, via OpenCrate's Rekordbox XML writer (`convert::rekordbox_xml`) and baken-export (both formats, audio, analysis, artwork, player settings left alone); the stick's database is rebuilt with the chosen playlists plus the ones already on it that the computer's library has (others listed as leaving), backed up first; on-demand fixture test `stick_export`. 2026-10-24 (branch `stick-stable-ids`): baken vendored; the user's library id and Rekordbox track ids on the stick, numbers kept between exports, Engine rows reused (see "Status and handoff"). Still to do: the developer's player tests (Rekordbox on the stick, SC6000 done without Rekordbox import, CDJs), Engine DJ libraries as the source (analysis generated, MP3 offset)
- [ ] OneLibrary export from any library, not only Rekordbox: Engine DJ playlists (later Serato, Traktor) onto a CDJ stick with their cues, loops and grids, through OpenCrate's model and the existing offset rules. Neither Engine DJ nor Serato can do this, so it's something only OpenCrate offers
- [ ] Incremental USB sync (copy only changes), keeping both formats in step. Seen 2026-10-21: exporting all playlists rewrites every playlist and re-checks every track on the stick (slow), while one playlist is quick; only write the playlists and tracks that changed
- [ ] Pre-gig check extended: every file readable, analysed, supported by the target player
- [~] Format check in Check USB stick (`usb::check`, read-only). Done 2026-10-20: which formats the stick has, and playlists only in one, playlists with different tracks or order, and files only in one (`usb::compare_formats`). On the developer's stick it found a 1-track "Progressive house" playlist only in `export.pdb` (an older name of "Progressive House"); confirm on an older player. Still to do: cue differences (needs cue reading from both), a repair that rewrites the out-of-date one (a write: backup first, Rekordbox closed)
- [ ] OneLibrary's database key is reverse-engineered (as in `rbox`), not licensed. Before a public release that writes OneLibrary, ask the developer to contact AlphaTheta about official support (they invite other makers to join); don't publish it without the developer's go
- [ ] Player preferences, later stage (can break things, so last in M6): edit the settings each app gives its external players, exactly as that app does. Rekordbox USB profiles (MYSETTING.DAT, MYSETTING2.DAT, DJMMYSETTING.DAT, DEVSETTING.DAT), Engine DJ's player settings, and each further supported app's; named profiles, validated before writing, backed up
- [ ] Investigate what Engine DJ writes to a stick for player preferences; report back
- [ ] Ask the developer to test on real hardware before marking anything here done: at least one OneLibrary player (CDJ-3000X, XDJ-AZ or OPUS-QUAD) and one Device Library player (CDJ-2000NXS2, or a CDJ-3000 on firmware below 3.30)
- [ ] **Own library id for Rekordbox sticks without a Rekordbox library** (agreed 2026-10-29): when OpenCrate writes a Rekordbox stick and no Rekordbox library is on the computer, it uses baken's fixed library id `3933607398` (`pdb::rows::MASTER_DB_ID`), the same on every OpenCrate stick of every user. Instead: generate a random library id once, keep it in OpenCrate's library settings (`stick_library_id`), use it when `rekordbox_db::library_id` finds none, and switch to Rekordbox's real `DBID` once it appears (track and playlist numbers are kept by path, so nothing is renumbered). Tests: two OpenCrate installs never share an id; the id stays the same between exports; the Rekordbox id wins when present. Check on a CDJ and in Rekordbox that a stick with the new id still loads

### M6b — Automatic sync (after beta starts; needs M4's two-way groundwork)
Core feature, no module: its own folders (`src-tauri/src/features/autosync.rs`,
`src/lib/features/autosync/`), using M4's sync engine with no write path of
its own. Start with a short plan and wait for approval.
- [ ] Sync profiles (Sync → Automatic, saved in OpenCrate's DB): name, the libraries taking part (Rekordbox, Engine DJ, sticks, later other apps), the scope for each (everything or chosen playlists, e.g. gig crates to Engine DJ but not the archive), mode and conflict rules
- [~] **Mirror** mode: one "primary library"; the others are made to match it (Merge or Rewrite, as today). Changes made in the others are listed in the summary as "will be overwritten". First piece done 2026-10-20 (`features::sync::sync_auto`, opt-in setting `auto_sync_primary`): with Rekordbox as the primary library, quitting Rekordbox runs the usual Rekordbox → Engine sync (Merge, one way) when Rekordbox changed; skipped with a message when Engine is open, there's a conflict, >200 tracks change or the two were never synced by hand
- [ ] **Multi-way** mode: a change in any library taking part goes to the others, through M4's baseline and conflict rules
- [ ] Triggers: at startup when a library's fingerprint changed since the last sync (startup stays fast: compare fingerprints only, sync in the background after the first screen), and when a DJ app closes (`apps::running()` already drives the status bar; act on its open → closed transitions). A library whose app is open waits until it closes; a stick only when it's plugged in
- [ ] Before writing, a summary (e.g. 12 cue changes, 2 new playlists, 1 conflict) with Sync / Review / Skip. "Sync without asking" is opt-in per profile and still stops at conflicts
- [ ] Every run is backed up, logged and undoable as one (M4's run ID)
- [ ] Manual and changelog updated (CLAUDE.md)

### M7 — Library health, round two
- [x] Smart fixes: remove the artist from the title when it repeats the artist field ("Cristina Lazic - Jumpin' (Original Mix)" with artist "Cristina Lazic"; today the split only runs on tracks without an artist)
- [x] Smart fixes: remove a store-style label suffix from the title when it matches the label or the album's "… - Label" part ("Jumpin' (Original Mix) - Bamboleo", album "Cabeza Ep - Bamboleo Records")
- [~] Online lookup: **cover art done** on branch `metadata-lookup` (this computer, iTunes, Deezer, Discogs with the user's token, MusicBrainz + Cover Art Archive; rate limits kept). **Tag lookup done** (Tidy → Find tags online: album, year, label, genre from iTunes, Discogs, MusicBrainz; empty fields only by default, preview, undo). Still to do: AcoustID fingerprinting (needs a Chromaprint module)
- [x] Shrink embedded artwork for players (Tidy → Artwork → Shrink; branch `metadata-lookup`)
- [x] Relink missing files (Tidy → Moved files, `relocate.rs`: size + duration + artist/title; a fingerprint would only add re-encoded copies)
- [x] Exact duplicate detection: byte-for-byte (SHA-256, `library/dupfiles.rs`) and audio-data-only (`songs::audio_hash`, ignores tag differences); Tidy → Duplicate files. A fingerprint is only needed for the same song in different encodings (MP3 vs FLAC, re-rips), which is also what AcoustID needs: decided 2026-11-20: build it if easy, as the pure-Rust `rusty-chromaprint` crate inside core (no module; check size first): local fingerprints for cross-format duplicates and relinking, then the AcoustID lookup (needs an application key)
- [ ] Rename and organize files by template, with preview
- [ ] Play history across apps; "not played in X months"; tracklist export (nice to have, no priority)
- [ ] Scheduled backups
- [ ] Tidy → Health: flag files whose ID3 tags are malformed (invalid language code, a non-numeric track number or year such as "B2", a bad date frame "TDAT"); they show up in the log as `symphonia_metadata` / `lofty` warnings today, Tidy doesn't see them. Offer to repair what can be repaired (found 2026-10-28)

### M3b — OpenCrate's own library (the goal: OpenCrate as the main library) — done (developer confirmed 2026-11-20)
Agreed with the developer 2026-10-24. The end goal: drag files, folders or whole playlists into OpenCrate that no DJ app has analysed, have OpenCrate analyse them, and send them to Rekordbox, Engine DJ or a USB stick (either format), or keep them only in OpenCrate. Later OpenCrate is the main library and the DJ apps follow it.
- [x] **OpenCrate library as a source** (new source kind `opencrate`, one per app: `Library::own_source` / `own_add`, `audio::import`; command `add_music`): done 2026-10-24: **+** in the sidebar header → Add files / Add folder / Add folder as playlist (pickers); tags, length, bitrate read from the files (never changed; unreadable files still become a track named after the file; 793 real files in 0.4 s), a file already there isn't added twice (by NFC / case-insensitive path), the library is never re-imported (no fingerprint, `parse_source` refuses it, test), removing it empties it (asked first). Reworked the same day after the developer's feedback: the library always exists (created by `list_sources`), is in the sidebar from the start with the same **+** / right-click menus as the DJ libraries (New playlist / folder, Rename, Delete, Add files here…) and its playlists are edited in OpenCrate's own database (`Library::own_apply_path_edits`: the same `PathEdit`s as the DJ writers, one transaction, tested); the welcome screen shows while nothing is imported and the library is empty. Still to do: **adding tracks from another library (drag onto an OpenCrate playlist, or 'add this playlist to OpenCrate' with the keep-analysis choice)**, **a music folder setting for files OpenCrate creates or copies (conversion output, copies from imported sticks; the developer chose the database location first)**, **drag files in from Finder / Explorer (tried 2026-10-24 on macOS with Tauri's native drop on: files were added, but it broke every in-window drag (tracks onto playlists, onto decks, reordering, columns), so it's off again everywhere; the window still never opens a dropped file. Needs the in-window drags rewritten with pointer events, then the native drop can be on)**, ratings and tag edits saved into OpenCrate's own tracks, folder trees as nested playlists, watching folders
- [x] **Which analysis a track uses** (grid, tempo, key; later cues): when a playlist from Rekordbox / Engine DJ / another app is added to the OpenCrate library, the developer chooses per library, playlist or track whether OpenCrate **keeps that app's analysis** or **uses OpenCrate's own**. Same for every app, today's and future ones. Default behaviour (agreed 2026-10-24): keep the app's own where it has one, OpenCrate's only where there is none (as Sync's "fill gaps" rule). A setting for tracks that arrive with an analysis: **Ask me each time** (the starting setting for new users: a popup "Keep Rekordbox's analysis / Re-analyse with OpenCrate", with a "don't ask again" box that stores the choice), **Keep the app's analysis**, or **Always re-analyse with OpenCrate**; changeable in Settings. Replacing an app's grid with OpenCrate's is an explicit opt-in, backed up and previewed like every write. Needs both analyses stored per track (the app's, linked by path via `sync::identity`, and OpenCrate's), with the chosen one marked, and the conflict rules of the sync design applied (`always from library X / OpenCrate's own / ask`)
- [x] **Analyse** the tracks without an analysis (developer's go 2026-10-24: automatically, in the background). Done: feature `analysis` (`src-tauri/src/features/analysis.rs`, `src/lib/features/analysis/`): a worker thread analyses the OpenCrate library's tracks one at a time (at startup + whenever `add_music` emits `library-music-added`; decoupled by event), through `analysis::analyse` and the `krate-beats` program, saving tempo + grid into the track (`Library::own_save_analysis`, table `own_analysis` = done / why not, so nothing is retried forever); status bar "Analysing 3 of 12: title", lists reload every ~2 s (`krate:tracks-changed`), right-click **Analyze** queues a track again. Checked end to end on 8 real tracks (`e2e` in the scratch project): 7 exact tempo, first beat within 14 ms of Rekordbox's, one wrong (142.4 vs 135.0 BPM); ~7 s per track. The module is found installed (`modules/beat-analysis/`: `krate-beats` + `beat_this.onnx`) or, in development builds only, in this checkout (`target/{release,debug}/krate-beats`, `test-libraries/bench/beat_this_small0.onnx`: run `cargo build --release -p krate-beats` once). **Before a release can offer it:** package the module (`scripts/` build + sign + `modules.json` entry in OpenCrate-releases, per platform; the 10.6 MB model could be gzip-compressed, ~3 MB), check `modules::install` unpacks it as the worker expects, then add it to the manual / changelog. Still to do: key (libKeyFinder port), waveform for OpenCrate's tracks (the list shows none), a setting to switch automatic analysis off, analysing tracks from other libraries (the keep / re-analyse choice), thread priority, a pause when on battery (`power.rs` exists)
- [x] **OpenCrate as master, kept in step with Rekordbox** (developer 2026-10-27). This is the approved hub design (`docs/design/two-way-sync.md`: "OpenCrate is the hub"; M4 groundwork, M6b multi-way) with OpenCrate's own library as the hub, opt-in with a warning (else OpenCrate stays a sync manager, as today). Adds to that design:
  - **Takeover** (once): import `master.db` completely, keeping Rekordbox's library id (`djmdProperty.DBID`; today only read at stick export, never stored) and each track's Rekordbox id (`track_links`), and Rekordbox's analysis files (`share`); offer to move songs that live inside Rekordbox's folders (e.g. `~/Music/PioneerDJ/Imported from Device`) somewhere OpenCrate owns. OpenCrate's copies of cues/loops/grid/info (`track_versions`) already survive uninstalling Rekordbox.
  - Kept in step both ways through M4's baselines and conflict rules; still missing for Rekordbox (M4 "Sync Engine DJ → Rekordbox"): loops, new tracks (rows + analysis files, re-verified per Rekordbox version; check Cloud Library Sync) and playlists.
  - **Sticks:** written from the hub under Rekordbox's library id. Found 2026-10-27: syncing a stick from a computer whose Rekordbox lacks some of its songs empties those playlists (Rekordbox does it too; OpenCrate's export refuses since 0.1.21), and a stick written under one library id with songs that library doesn't know is the likely way to confuse or corrupt it. Songs only a stick has are imported first.
  - Order: takeover → stick export from OpenCrate's library → Engine DJ from it → new songs and playlists into `master.db` → M6b multi-way.
- [x] **Outputs from the OpenCrate library**, easiest and safest first (the stick exporter and Engine's writer already take any `ParsedLibrary`): USB stick in either format (Rekordbox sticks need analysis files: `baken-export` can generate them from audio, to confirm for unanalysed tracks), then Engine DJ, then Rekordbox last (new tracks plus their analysis files into `master.db` is the riskiest write)

- [x] **Where OpenCrate's data lives** (developer's request 2026-10-24: "in settings you should be able to set/change the location of your library", meaning the database): Settings → General → OpenCrate's data (`krate_core::datadir`, commands `data_location` / `move_data` / `use_standard_data_folder` / `data_problem`). A pointer file `data-location.json` in the standard folder (the database can't hold it); applies at the next start; moving = copy backups / tag backups / modules (`copy_missing`, temp name + rename, repeatable), each `krate.db` by SQLite's `VACUUM INTO` (consistent while open, integrity-checked), a second pass for what changed meanwhile, `first_difference` check, then the pointer; destination must be an empty folder outside the data folder; the old folder is never deleted; a chosen folder that's missing at startup → empty in-memory stand-in and a screen that says so (never silently the standard folder). Development builds keep their `dev/krate.db` inside the chosen folder. Still to do: test with a real move (developer), removing the old copy from the app, free-space check before copying

### M3c — Preferences like Engine DJ's (developer 2026-10-25: later, before beta / final; not urgent)
Engine DJ's Preferences (Performance and Library tabs, screenshots from the developer) as a model for OpenCrate's Settings. Already there: output device (Settings → Audio), waveform style (Blue / Tri-band / RGB), waveform frame rate, EQ. To add, grouped as in Settings:
- [x] **Analysis** (Settings → Analysis, new page): **Auto analysis** on / off and the battery pause (**done**, Settings → Analysis); **BPM range** (Engine: 58-115, 68-135, 78-155, 88-175, 98-195; where the analyser folds half / double tempos: the "BPM range setting" noted under M3); **Key notation**: Sharps / Flats / Open Key / Camelot (a display choice for the Key column, decks and Tidy; the stored key stays as the file or app wrote it; Rekordbox and Engine use their own, so it is converted on display); a "re-analyse tracks without a key" action for tracks analysed before key detection existed
- [x] **Audio** (extends Settings → Audio): **sample rate** (44100 / 48000 / ...), **buffer size** (latency against crackles; Engine: 512), **output channel pair** (Engine: "Audio Output 1/2", for a DJ interface; cueing to headphones on 3/4 is a bigger feature, M11)
- [x] **Playback** (Settings → Player & mixer): **track start position** (cue position or track start; today a loaded track always lands on its cue), **sync mode** (Bar / Beat / Tempo) and **sync button action** (Toggle / Shift disable) if the decks' sync gets more than one mode, **cue / loop quantization** (snap new cues and loops to the beat grid: off / 1 beat / ...; check what the cue editing already does), **time format** (Engine's Dynamic / Static, explained by the developer: *Static* shows the track's original time, unaffected by the tempo slider; *Dynamic* scales elapsed / remaining time with the pitch / tempo change, so it shows the real time left at the new tempo; check which one the decks show today and make it a setting), **waveform zoom** (seconds of track shown on the scrolling waveform, a slider; today fixed)
- [x] **Library** (Settings → General or Library): **cue / loop type** to show and sync (memory cues / hot cues; ties in with the sync design's "hot cues only / memory cues only / both"), and a place for other library-wide options
- Not copied (out of scope): stems, Apple Music / Serato / Traktor library integrations, SoundSwitch export, Sync Manager export
- Every new option goes into `docs/MANUAL.md` (Settings) and the changelog when it is built; settings are stored through `getSettings` / `save` like the existing ones
- Built 2026-11-20 on `preferences-m3c`. Unverified by hand: audio rate/buffer/channel pair on real multi-channel hardware, Bar sync, the key search and BPM folding on a real library. The Rekordbox writers don't honour the cue-type setting yet (needs a decision on semantics); the deck cue list filter reads the setting when opened.

### M8 — Import pipeline
- Decision (developer, 2026-11-20): **no separate inbox / watched folder.** Instead, settings that run the existing tools whenever a track enters the library or a playlist:
  - [ ] On import: look up missing artwork and tags (the Tidy lookups), apply Smart fixes, shrink oversized artwork, analyse (beats, key), optionally convert to the default format. Each its own setting, off by default except where harmless; every change backed up and undoable like Tidy's
  - [ ] Same hooks when adding a track to a playlist (only for tracks not yet checked)
- [ ] Optional: Bandcamp / Beatport purchase downloads (purchases only, store's own login page, sessions in OS keychain, never passwords). Check terms of service and report first.

### M9 — More DJ apps
- [x] Traktor (`collection.nml`): read-only import as a snapshot source (`parsers/traktor_nml.rs`, `SourceKind::TraktorNml`, Other… → Traktor collection…): tracks, rating, key, grid (AutoGrid cue + BPM), cues, loops, playlists. **Developer has no Traktor library; checked against four public sample collections (Traktor Pro 4 fixture from surco-app/surco, dj-data-converter, traktor-2-playlist, mixarc samples: Windows and Mac paths, cues, loops, playlists), not against a real library on disk.** MP3 cue offset measured (`audio::mp3`).
- [x] Traktor as a sync target (`convert::traktor_nml`, byte-preserving splices of `collection.nml`, newest version auto-detected): playlists/folders and new songs (Merge, opt-in Rewrite), track info and ratings, cues/loops/constant beatgrid (fill gaps, overwrite opt-in), verified backup, refuses while Traktor runs. Tested with fixtures and a copy of a real 4.4.1 demo collection; **not yet verified by opening the result in Traktor**. Open: check that in Traktor (new entries without `AUDIO_ID`, new playlists, cues), cue colours, variable-tempo grids, Windows paths (`VOLUMEID`)
- [ ] VirtualDJ (`database.xml`, per-drive databases)
- [ ] Serato: investigate the 4.0 library format and cue/grid tags in audio files first; back up files before writing
- [ ] Mixxx (SQLite)
- [ ] Translation warnings for anything that doesn't map cleanly
- [ ] Cue offset rules for each new app pair, measured on real files like the Rekordbox ↔ Engine DJ MP3 rule
- [ ] Tag and colour mapping between apps: Rekordbox My Tags, Serato crates and colours, Traktor ratings and comments, Engine DJ's equivalents; anything without a match stays in OpenCrate with a warning
- [ ] Sticks exported as OneLibrary by Traktor Pro 4, djay Pro or VirtualDJ: check that OpenCrate reads them correctly
- [ ] Import the Apple Music / iTunes library (playlists, ratings, play counts)
- [ ] Streaming-service tracks in playlists (Beatport, Beatsource, TIDAL, SoundCloud): shown as unavailable and skipped by sync, with a warning

### M10 — Cloud and multi-computer sync
- [ ] Library sync via exported change files (never live databases in synced folders)
- [ ] Per-machine music root for relative paths
- [ ] Detect online-only placeholder files; never trigger mass downloads; warn before gigs
- [ ] Self-hosted / cloud backends (evaluate OpenDAL or an rclone module); cloud backup. Named targets (developer, 2026-10-21): **Dropbox, Google Drive, OneDrive, iCloud Drive**, and a **local server / NAS** (SMB share or a small OpenCrate server); syncing to **and** from them, e.g. a second computer picking up changes made on the first. Report on the approach (sync folders on disk vs. each service's API vs. an rclone module) before building
- [ ] Rekordbox Cloud Library Sync: test what OpenCrate's writes do with it once the developer has a subscription (OpenCrate already warns when a library uses it)

### M11 — Later
- [ ] A track information panel, like Rekordbox's info icon on the right of the track list: everything about the selected track in one place (summary, file, tags, analysis, cues, which libraries have it). Placement undecided (side panel, a tab of the bottom panel, or a window); developer's Rekordbox screenshots of 2026-10-28 are the reference
- [ ] Hot cue behaviour setting (Settings → Player & mixer): toggle (tap jumps and plays, today's) or hold (plays while held, back to the cue on release, like CDJ cue)
- [ ] Mixing extras: crossfader, beat jump, filter and effects, headphone cue output, keyboard shortcuts
- [ ] DJ controller support and set recording
  - [x] Groundwork (branch `deck-control`): the decks' button rules moved from the window into Rust (`krate_core::deck`, unit-tested against a fake engine). Everything goes through one serializable `DeckAction` (`features::player::dispatch`), the window mirrors the `deck-changed` event, so MIDI controllers and DVS can drive the decks without JavaScript, also with the window hidden. Still in the window: confirming a load into a playing deck, the DJ-library save after cue edits (`deck-edits-saved`), and remembering Quantize (sent to Rust at start). No user-visible change; not yet tried by hand in the app
- [ ] **Engine Remote Library** (what the developer calls "Engine Link"; Engine OS 3.0+, 2023): with Engine DJ open on a computer on the same Wi-Fi / LAN, an SC6000 / Prime shows the computer's whole Engine library "over the air" and plays from it, after the computer confirms the player's connection request. Wanted in OpenCrate so the library the players browse is OpenCrate's own (developer 2026-10-29). **Captured 2026-10-29** (Wireshark, Engine DJ 5.1.0 on a Mac, SC6000; capture kept by the developer in `~/Documents/OpenCrate files/Wireshark/remote-library.pcapng`, 127 MB, contains library metadata and one audio file). What it showed: **nothing is encrypted or signed** (only the trust popup). (1) Discovery: the player broadcasts UDP `"EAAS" 01 00` to 255.255.255.255:11224 about every 2 s; the computer answers unicast from :11224 with `"EAAS" 01 01`, a 16-byte id, its name (UTF-16BE, length-prefixed), `grpc://<ip>:50010` and its Engine version string. (2) Plain gRPC over HTTP/2 without TLS on :50010: `networktrust.v1.NetworkTrustService/CreateTrust` (player GUID + name "SC6000"; answered after the user confirms on the computer), then `enginelibrary.v1.EngineLibraryService`: `GetLibrary` (the playlist tree), `GetTracks` (paged, per track id `"<trackId> <library uuid>"`, title, artist, album, BPM, key, year, length, genre and the artwork PNG), `GetTrack` (file path and size, plus the same zlib blobs Engine keeps in its database: trackData, beatData, quickCues, loops), `EventStream` (the computer pushes changes, open for the whole session) and `PutEvents` (the player sends cue / loop / play data back). (3) Audio over HTTP/1.1 on :50020: `GET /ping`, `GET /download/%3C<url-encoded absolute path>%3E` returns the file (`application/octet-stream`, user agent `EngineOS/1.0 DenonDJ`). So the player doesn't copy the database; the computer has to answer these calls. **Feasible in Rust** (tonic / prost for gRPC with protobuf schemas written from the captures, a small HTTP file server, UDP discovery), and OpenCrate already holds the data and writes the same blobs for Engine. **Second capture 2026-10-29** (`remote-libary2.pcapng`, same folder; search for "0Nly 0Ne", load it, delete 2 cues and add 2, power the player off): the same services plus `SearchTracks` (request: query text, a 2-byte field list `01 02` for what to search in, page size 20, sort `{field 4, direction 1}`; the answer has the same track list shape as `GetTracks`, with a second call for the filter lists: genres, artists, titles, BPMs, keys that match). The player's id (`0bd27d00-…`) and the library id in every track id (`<trackId> <library uuid>`) were identical in both captures. **A cue edit on the player is a `PutEvents` pair**: the first message holds, for the track, the whole new `quickCues` zlib blob (qCompress, as in Engine's database) plus one entry per hot cue slot (slot, position as a float, a small blob with the colour), the second the track's BPM and key; the player sends one pair per edit and a last pair when it is switched off. No answer content (empty messages). The trust prompt is the player's `CreateTrust` call: it only comes when the player connects, so a player that is already running and not reconnecting shows no prompt after Engine DJ restarts; restarting the player connects again and asks (as the developer saw). **Third capture 2026-10-29** (`remote-library3.pcapng`; library edited on the computer while the player was connected, changes showed on the player at once, also on the playing track): the computer pushes small events on the one open `EventStream` call, and the player re-reads what it needs: `{3}` library tree changed (the player calls `GetLibrary` and `GetTracks` again), `{4: playlist id [, ids]}` a playlist's contents changed, `{5: track}` a track's info changed (the same track message as in `GetTracks`, e.g. a new title), `{6: track performance}` cues / loops / grid changed (the same shape the player sends in `PutEvents`: track id, the compressed blob, one entry per hot cue with slot, name, position, colour). Notes, protocol and the legal position are in `docs/design/engine-remote-library.md`. Still to do: (a) a capture of a track without artwork or analysis; (b) a legal check and report before any implementation (reverse engineering for interoperability, clean implementation from captures, no Denon code, firmware or assets; GPL-3.0 project; not legal advice); (c) design: serve only after an explicit confirmation, only to players the user trusted, only library tracks (never arbitrary paths), only on the local network; it can't run together with Engine DJ (same ports 11224 / 50010 / 50020), so OpenCrate must detect that; what `PutEvents` writes back (cues made on the player) goes into OpenCrate's library as a version; (d) a first read-only prototype (discovery, trust, GetLibrary, GetTracks, GetTrack, download) tested on the SC6000; protocol changes with Engine OS updates are a risk
- [ ] Stream tracks from the computer to players over the network like **Rekordbox's PRO DJ LINK** (the Rekordbox counterpart of the item above). Reverse-engineered (Deep Symmetry's beat-link / dysentery); check licences and the legal position first and report; needs real hardware
- [ ] Next-track suggestions; stem export (ML module)
- [ ] Code signing (Apple Developer ID, Windows) to remove first-launch warnings (wanted before beta, see Release stages)
- [ ] Phone companion app

---

## How to work on this

- Follow CLAUDE.md (branches, no direct `main` changes without approval, manual and changelog updated in the same branch).
- One milestone at a time, in order, unless the developer says otherwise. Start each with a short plan and wait for approval.
- Tick boxes here in the same branch as the work; move items to "Done" at release.
- When something needs real software or hardware to verify (Rekordbox opening a library, a CDJ reading a stick), stop and say exactly what to test.

### Tidy restructure (2026-11-20)
Tidy's ten tabs are now a side list in three groups (Tags: Smart fixes, Genres & artists, Find tags online; Files: Health, Duplicates, Moved files, Artwork; USB stick), each tool with a hint line, the list resizable. When the libraries are kept in step (`libraries_in_step`: push, pull and mirror all on, plus both Tidy write targets on) the library choice and "Changes go to" boxes are hidden; Tidy then works on OpenCrate's whole library. Tried by the developer in the running app (2026-11-20).
