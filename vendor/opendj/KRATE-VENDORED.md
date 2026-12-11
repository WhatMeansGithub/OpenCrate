# openDJ's controller support, vendored in OpenCrate

MIDI and HID controller support from **openDJ**
(https://github.com/openwave-studio/opendj), which runs Mixxx's controller
mappings.

- Commit: `e7d4292c13680bfb21c7171a279c41a650fb1e0d` (2026-12-10,
  version 0.9.8-dev).
- Licence: **GPL-2.0-or-later** (`LICENSE`, `NOTICE`), compatible with
  OpenCrate's GPL-3.0. `crates/mapping` alone is MIT OR Apache-2.0 (its own
  licence files).
- `res/controllers` is Mixxx's mappings (GPL-2.0-or-later, `lodash.mixxx.js`
  MIT), plus openDJ's own files. Each keeps its authors' notices; see
  `res/controllers/README.md`.
- `NOTICE` is openDJ's whole notice, unchanged, so it also names parts that
  are not vendored here.

Connected to the app through `crates/krate-controllers` (controls to deck
actions) and `src-tauri/src/features/controllers.rs`. The wiring guide is
`crates/controllers/KRATE-INTEGRATION.md`. `res/controllers` and the
repository's `controllers/` are bundled together as the `controllers`
resource folder (`src-tauri/tauri.conf.json`).

## What was copied

| Here | Upstream |
| --- | --- |
| `crates/control` | `crates/control` (`[Group],key` control registry) |
| `crates/controllers` | `crates/controllers` |
| `crates/mapping` | `crates/mapping` |
| `crates/script` | `crates/script` |
| `res/controllers` | `res/controllers`, unchanged |
| `crates/mapping/tests/examples` | `website/schema/controller-mapping/2/examples` (CC0) |

The folder layout matches upstream, so relative paths still work. Nothing else
of openDJ (engine, UI, library, ...) was copied.

## Every change

Workspace:

- The four crates are members of OpenCrate's root `Cargo.toml`.
- `version`, `edition` (2021) and `license` are written out in each crate
  instead of coming from `workspace.package`.

`crates/controllers`:

- `Cargo.toml`: `zip` 9 -> 4 (already in OpenCrate's lock file);
  `opendj-engine` dev-dependency removed; the iOS-only `rquickjs` bindgen
  dependency removed; `core-foundation-sys` removed.
- `src/added.rs`: one line, for zip 4's `ZipFile::name()`.
- NI host agent removed (`src/ni_agent.rs`, its `mod` line, its use in
  `src/manager.rs`). Only effect: the Komplete Kontrol M32 keyboard's knobs
  stay in its MIDI mode.
- `src/layout.rs` test `layouts_cover_their_mappings`: skips openDJ Lite's
  `-Lite.midi.xml` mappings, which are not vendored.
- Tests that need openDJ's audio engine removed: `tests/mappings.rs` (80),
  `tests/hid.rs` (15), `tests/view.rs` (7), `tests/lift.rs` (1),
  `tests/lite.rs` (9, openDJ's Mac App Store build). Examples
  `lift_all.rs` and `docs_controls.rs` removed.
- `tests/krate_dn_x1700.rs` (new, OpenCrate's own, GPL-3.0): checks
  OpenCrate's Denon DN-X1700 mapping in `controllers/` at the repository
  root. Keep it when updating.
- `tests/load_all.rs` (new): the four tests from `mappings.rs` and `hid.rs`
  that work without the engine, including "every bundled MIDI and HID mapping
  loads and takes its messages". It uses an empty control registry.

`crates/mapping`:

- `tests/files.rs`: reads the spec examples from `tests/examples`.

Changes for connecting it to OpenCrate (`crates/controllers`):

- The MIDI client and port names and the messages users see say "OpenCrate".
- `eprintln!` replaced by the `log` crate (`log` added to `Cargo.toml`); one
  in a `host.rs` test remains.
- `lib.rs`: `set_mappings_dir`, so the app can say where the bundled mappings
  are; `default_mappings_dir` looks there first.
- `manager.rs`: a device with no mapping is opened (as a keyboard) only while
  MIDI learn runs, so its port isn't taken the rest of the time.
- `manager.rs`: a message that a device with two ports sends on both (the
  Denon DN-X1700) is handled once: the same bytes from the other port of the
  same device within 30 ms are dropped.
- `manager.rs` (macOS): a permanent `midi-notices` thread opens CoreMIDI
  first, so plug and unplug notices keep arriving after controller support is
  switched off and on.

Unchanged on purpose: the `OPENDJ_*` environment variables and the
`cfg(target_os = "ios")` code.

## Updating

Copy the folders from a newer openDJ commit, redo the list above, and run:

```sh
cargo test -p opendj-control -p opendj-controllers -p opendj-mapping -p opendj-script
```
