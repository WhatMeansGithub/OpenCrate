# Checking the port against xwax

`opendj-timecode` is a line-by-line port of the timecoder in Mixxx's
`lib/xwax` and is meant to decode exactly as it does. This folder checks that.

- `harness.c` runs the C timecoder over raw audio and prints, every 64
  frames, the position (or -1), its age and the pitch.
- `examples/oracle.rs` renders the test scenes (`tests/common/scenes.rs`)
  and prints the same lines from the Rust decoder.
- `compare.sh` fetches the C files from a pinned Mixxx commit, builds the
  harness, and compares both decoders on all 14 formats, 9 scenes (playing,
  ±8 %, backwards, scratching, needle drops, noise, a lifted needle, phono
  level) and three settings (line, phono, alpha-beta filter): 378 runs.
  Traktor MK2 has no generator, so its runs decode Traktor's MK1 tone, which
  still exercises every line of the MK2 decoder.

```sh
crates/timecode/oracle/compare.sh            # compare
crates/timecode/oracle/compare.sh --golden   # and rewrite tests/golden
```

It needs a C compiler, curl and network access. `tests/oracle.rs` keeps every
16th line of the C output for the cases in `golden.list` and checks them in
CI without either.

When Mixxx changes `lib/xwax`, port the change, bump `MIXXX_COMMIT` in
`compare.sh` (and the commit named in `src/lib.rs`), and rerun with
`--golden`.
