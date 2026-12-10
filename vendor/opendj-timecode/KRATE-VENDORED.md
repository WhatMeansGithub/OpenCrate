# opendj-timecode, vendored in Krate

This is the `crates/timecode` crate of **openDJ**
(<https://github.com/openwave-studio/opendj>), copied at commit
`e7d4292c13680bfb21c7171a279c41a650fb1e0d`. It decodes timecode vinyl and
CDs for DVS. Krate uses it through a path dependency of `krate-core`
(`audio::dvs`); it isn't published on crates.io.

## Licence

**GPL-3.0-only** (`LICENSE`; openDJ as a whole is GPL-2.0-or-later, this
crate is not). It is a Rust port of xwax's timecoder, Copyright (C) Mark
Hills, as Mixxx ships and extends it in `lib/xwax` (Mixxx commit 3eb7d1e);
the filters, Kalman filter, MK2 decoder and matrix maths are Copyright (C)
the Mixxx Development Team. See the header of `src/lib.rs`. OpenCrate is
GPL-3.0, so the two are compatible.

## Changes from openDJ

- `Cargo.toml`: `version` and `edition` written out (openDJ inherits them
  from its workspace).
- `LICENSE` added: the GPL-3.0 text (openDJ's `res/windows/LICENSE-GPL3.txt`).
- This file added.

The sources are unchanged. It is listed in `exclude` in Krate's workspace
`Cargo.toml`, so it builds as a dependency (optimised in dev builds too).

## Tests

`cargo test -p opendj-timecode`. `tests/oracle.rs` compares with xwax's C
decoder and runs on Linux only. `oracle/compare.sh` (fetches Mixxx's C
files over the network and compiles them) was not run here; it is only
needed when porting a change from Mixxx.
