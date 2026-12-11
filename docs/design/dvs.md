# Design: DVS (timecode control of the decks)

Status: **built, not yet tried on hardware.** Decoder
(`vendor/opendj-timecode`), deck logic (`audio::dvs`), capture
(`audio::dvs_input`), driving the decks (`deck::dvs`), the thread and
settings (`src-tauri/src/features/dvs.rs`) and UI (`src/lib/features/dvs/`).

One difference from the proposal below: the decoder runs on its own thread
(woken by every input buffer), not in the output callback, and reaches the
engine as commands. Passthrough is not built.

A turntable or CD player plays a timecode signal instead of music; OpenCrate
reads it on an audio input and plays the loaded track at that speed,
direction and (in absolute mode) position. The behaviour follows openDJ
(`crates/engine/src/vinyl.rs`), which follows Mixxx's vinyl control.

## Pieces

```
input device -> input callback -> ring buffer
                                      |
output callback:  drain -> Timecode::submit -> Timecode::reading
                          DvsDeck::update(reading, deck) -> DeckCommand
                          deck renders the block
```

- `Timecode` (one per deck input): xwax's decoder. Gives speed, position,
  level, "scratching", and where the record's label starts.
- `DvsDeck` (one per deck): modes and rules. Gives
  `DeckCommand { speed, position_ms, playing }`.
- Neither allocates after being made, so both run in the audio callback.
  The lookup table (`Lookup::build`) and the `Timecode` are built off it and
  sent in with a command; the old ones are sent back to be freed.

## Formats

Serato (A, B, CD), Traktor (A, B), Traktor MK2 (A, B, CD), MixVibes (V2,
7"), Pioneer rekordbox DVS (A, B), djay (A, B). All decode; the generator
makes all but Traktor MK2, so MK2 can only be tested with real records.

A lookup table takes memory: about 6 MB (Serato side A), 12 MB (Traktor
side A), up to about 90 MB (Traktor MK2 CD). Build it only when DVS is on,
and drop it when DVS is turned off.

## Modes

| Mode | Deck speed | Deck position | Needle drop | Play button |
|---|---|---|---|---|
| Absolute | record's | where the needle is | jumps there | follows the record |
| Relative | record's | the deck's own | cue / nearest hot cue, or nothing | follows the record |
| Internal | last steady speed | the deck's own | ignored | the DJ's |

- **Absolute.** If the deck is more than 500 ms from the needle it jumps;
  below that it is pulled in over 250 ms, changing the speed by at most
  10 %. No pull while scratching (the position lags the speed). Past the
  track's end the deck waits.
- A loop, or a seek / hot cue while the record turns (`deck_moved()`),
  turns absolute into **relative**: the record can't follow either.
- **Internal** keeps the last speed that stayed steady for half a second,
  so braking the record or changing it doesn't leave a crawling deck.

**Needle drop**: a position more than 500 ms from where the record was
heading, or the first position after a lift. In relative mode the deck goes
to whichever of `drop_targets_ms` is nearest the needle (the caller passes
the cue point, the hot cues, or nothing, per the setting). Unlike openDJ, a
short loss of the position bits while scratching is not counted as a drop.

**Lead-in**: the first `lead_in` seconds of the record come before the
track. With the needle there the deck waits at 0:00. Set 0 for timecode CDs
and files; about 0 to 10 s is useful on vinyl (it also gives room to
back-spin past the start).

**Needle lift** (signal under -45 dBFS): after 15 ms the deck stops where
it is. A stopped CD player or turntable looks the same, which is right.

**Record end**: in absolute mode, a position past the format's safe point
turns the deck internal (status "record end") so the track keeps playing.
Putting the needle back before that point carries on in relative mode,
without a jump.

**Passthrough**: the deck plays the input itself (a normal record on that
channel); the record drives nothing. This is audio routing in the engine,
not part of `DvsDeck`: mix the ring buffer's audio into the deck's channel,
keep feeding the decoder, and don't call `update`. Use a fade when
switching, and note it adds the input-to-output latency to music, so with an
external mixer it is better done on the mixer (its phono input).

## Engine wiring

`engine.rs` gets an externally driven deck (speed, optionally a position) and
an external-mixer output. Per block, per DVS deck, before rendering:

1. `timecode.submit(all new input frames)`, then `timecode.reading()`.
2. `command = dvs.update(&reading, &DeckInput { .. }, block_seconds)`.
3. If `position_ms` is some, jump there (with the declick fade); then play at
   `speed`, ramping from the last block's speed; set the deck's play state
   from `playing`.

The externally driven deck must:

- accept negative speed and speed 0 (the current render stops a deck at the
  track's end only when moving forwards);
- play as a record does: no key lock or stretcher, sync, tempo fader or
  nudge while driven;
- call `dvs.deck_moved()` on seeks and hot cues from the UI or a controller,
  not on the jumps `DvsDeck` asked for;
- report the position at the start of the block, the same point the reading
  refers to, or absolute mode will hold a constant offset;
- on leaving DVS, keep playing at `DvsDeck`'s speed as the tempo.

With an external mixer each deck goes to its own output pair, with gain,
EQ and volume bypassed.

## Input capture (cpal 0.18)

- One input stream per device, however many decks use it: open it with
  enough channels for the highest pair wanted, and copy each deck's pair into
  its own ring. A DJ mixer or DVS interface is one device with several
  stereo pairs.
- `Device::build_input_stream::<T, _, _>(config, data_fn, error_fn, None)`,
  converting to f32 in the callback. Pick the config with
  `supported_input_configs()`: the output's sample rate if offered (the
  decoder takes any rate, and passthrough then needs no resampling), the
  output's buffer size, else the device's default. Same fallbacks and
  `notice` messages as the output (`open_stream`).
- The ring: single producer, single consumer, no locks, allocated up front.
  The `rtrb` crate does exactly this (small, no dependencies); a channel
  from `std::sync::mpsc` allocates and should not be used here.
- The output callback drains **everything** each time: the decoder needs
  every sample in order. If the ring overflows, count it and show it. (For
  passthrough, keep the queue short: drop the oldest when it grows past two
  buffers, as openDJ does.)
- The stream must live on the thread that made it, like the output stream
  (`Engine::start`). Reopen when the device or settings change; if it is
  unplugged, the ring runs dry, which must be treated as silence (submit
  zeros), or the deck would keep its last speed.
- Two different devices run on two clocks. Relative mode does not care; in
  absolute mode the pull absorbs the drift.

**macOS permission.** Capturing needs microphone permission:
`NSMicrophoneUsageDescription` in `src-tauri/Info.plist`, and, if the build
uses the hardened runtime, the `com.apple.security.device.audio-input`
entitlement. Without it the input is silent rather than an error, so check it
on a release build, not only in `tauri dev` (where the terminal holds the
permission). Open the input only when DVS is switched on, so nobody else is
asked.

## Latency

| Part | Typical |
|---|---|
| Input converter and buffer (128 to 256 frames) | 3 to 7 ms |
| Waiting for the next output callback | 0 to one buffer |
| Decoder and speed filter | 1 to 3 ms (more after a sudden change) |
| Output buffer and converter | 3 to 7 ms |

About 10 to 20 ms from needle to speaker with 128 to 256 frame buffers;
Serato and Traktor are around 10. Offer 64 / 128 / 256 frames, default 256,
and show underruns. The decoder runs in the same output buffer that is heard
(no extra thread), as in openDJ. A later refinement: add speed x measured
latency to the absolute position. Measure it first (loop an output back into
an input and time a click).

Positions read backwards come out about one register length late (19 ms for
Serato, about 11 ms for Traktor): xwax names the other end of the bits it
read. Too small to matter, and the pull hides it.

## Calibration and signal scope

Settings page, one block per deck, live only while it is open:

- **Scope**: left against right as a dot plot. A good signal is a round
  ring. A line means one channel is missing or both carry the same; a tilted
  or squashed ring means unequal levels or crosstalk; fuzz means noise or a
  bad ground.
- **Level** in dBFS with the -45 dB floor marked (too low: phono/line switch,
  gain), and clipping.
- **Reading**: speed in %, position, status, and the share of the last few
  seconds with a position (the quality figure).
- **Hints**: plays backwards when the record goes forwards: left and right
  swapped. Speed but never a position: wrong format or side, or key lock on
  the player.
- Gain slider and phono/line switch next to it.

Backend: the engine keeps the last few hundred input frames (decimated) in a
preallocated buffer per deck; the UI asks for them about 20 times a second
through a command in `features/dvs`. No events while the page is closed.

Deck panel: a status dot (position / speed only / lead-in / record end / no
signal) and the three modes (`.subnav`), plus Pass through.

## Settings

| Setting | Values | Default |
|---|---|---|
| DVS on, per deck | off / on | off |
| Input device | input device id | none |
| Input channels, per deck | 1/2, 3/4, ... | A 1/2, B 3/4 |
| Timecode, per deck | a `Format` name (`serato_2a`, ...) | `serato_2a` |
| Record speed | 33 / 45 | 33 |
| Input level | line / phono | line |
| Input gain | 1x to 32x | 1x |
| Swap left and right | off / on (to be added to `SignalSettings`) | off |
| Mode, per deck | absolute / relative / internal | absolute |
| Lead-in | 0 to 60 s | 0 |
| Needle drop in relative mode | nothing / cue point / nearest hot cue | nothing |
| Input buffer | 64 / 128 / 256 / 512 frames | 256 |
| Output mode | internal / external mixer | internal |

Quiet phono signals straight from a cartridge (about -50 dBFS) are below the
decoder's -45 dB floor: they need the gain, even with "phono" set.

## Testing without records

```sh
cargo run --release -p krate-core --example timecode_wav -- serato_2a serato.wav 10
```

Writes the signal at 0 % pitch, 44.1 kHz 16-bit stereo, and checks it by
decoding the file. Play it from a USB stick with **key lock off, pitch at 0,
sync and quantize off**; use lead-in 0. This tests the whole chain, level and
latency, and the pitch fader and jog wheel give speed changes, reverse and
drops (seeking). It does not test cartridges, wear or rumble.

## Licence

The decoder is GPL-3.0-only (from xwax); OpenCrate is GPL-3.0, so it can be
built in. Credit it where the app lists third-party licences.

## Work left

1. Test on the real chain, then tune the pull, smoothing and buffers; add
   speed x latency to the absolute position if needed.
2. Passthrough (a normal record on a deck's input).
