# rbox, vendored in Krate

This is **rbox 0.1.8** by Dylan Jones (<dylanljones@proton.me>), as
published on crates.io, licensed **GPL-3.0-only** (see `Cargo.toml`). Its
repository (https://github.com/dylanljones/rbox) is no longer available,
so Krate keeps a copy here and uses it through `[patch.crates-io]` in the
workspace `Cargo.toml`.

## Changes from 0.1.8

- `libsqlite3-sys` 0.33 → 0.38 (`Cargo.toml`), so it shares one SQLite
  with rusqlite 0.40 (needed by `baken-export`, ROADMAP M6). diesel 2.3
  accepts it; nothing else changed.

Offer the change upstream if the project comes back (or to its author).
