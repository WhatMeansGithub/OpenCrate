# Connecting controller support to OpenCrate

Notes for the step that wires `opendj-controllers` to OpenCrate's decks.
Names below are from the vendored code; "openDJ does X" refers to the upstream
app, which is not vendored.

## The model in one paragraph

Everything goes through one shared `Arc<ControlRegistry>` (`opendj-control`):
a map from `("[Channel1]", "play")` to an atomic `f64`. Controller threads
write to it (a button was pressed) and read from it (to light LEDs). The host
(OpenCrate) is the other half: it creates the controls, acts on what the
controllers write, and writes back the state. There are no callbacks into the
host (except raw keyboard notes); the host **polls** the controls.

(Rust: `ControlRegistry::new()` returns an `Arc`, a reference-counted pointer
that can be cloned across threads. `ControlHandle` is also an `Arc` inside, so
look a name up once and keep the handle.)

## 1. Create every control BEFORE starting

`registry.create(group, key, default, min, max, behavior)` returns the
existing control if the name is taken. If a mapping asks for a name that does
not exist, the library creates a `Behavior::Free` one (no range) and caches
its handle. So a control the host creates **after** `Controllers::start`
may be ignored or have the wrong behaviour. Create all of them first.

`min > max` panics in `set` (`f64::clamp`).

`Behavior` decides how MIDI 0..127 is converted:

| Behavior | Constructor | A mapped button/knob does |
| --- | --- | --- |
| `Toggle` | `reg.toggle` | each press flips 0/1 |
| `Push` | `reg.push` | 1 while held, 0 on release |
| `Linear` | `reg.create` | 0..127 -> min..max (64 = centre) |
| `CenteredOnDefault` | `reg.create` | 0 -> min, centre -> default, 127 -> max |
| `Indicator` | `reg.indicator` | output only (host writes) |
| `Free` | `reg.free` | raw; counters and relative steps (below) |

Aliases the mappings expect (`reg.insert_alias(alias, target)`):
`vu_meter`->`VuMeter`, `reloop_exit`->`reloop_toggle`,
`pitch_adjust`->`pitch`, `peak_indicator`->`PeakIndicator`. `[Main]` is
already treated as `[Master]`.

## 2. Reading what the controller did

Run one host thread (or timer) that polls about every 5-10 ms.
`handle.version()` changes whenever the value changes.

- **Toggle** (`play`, `pfl`, `keylock`, `sync_enabled`, `quantize`,
  `slip_enabled`, `loop_enabled`): act when the value changes. The host also
  writes these when the user clicks in the UI.
- **Push** (`cue_default`, `hotcue_N_activate`, `loop_in`, `beatsync`): a
  quick press and release can both happen between two polls, leaving the value
  0. Use `handle.pressed_ago()` (time since the last press) or remember
  `version()`; do not just test the value. openDJ's engine does this with
  `pressed_ago`.
- **Counted actions** (`LoadSelectedTrack`, `LoadSelectedTrackAndPlay`,
  `SelectNextTrack`, `MoveFocus*`, `GoToItem`, ...): must be `Free`. Each press
  adds 1. Take the count and subtract it:
  `let n = c.get(); if n != 0.0 { c.set(c.get() - n); }`
- **Relative steps** (`jog`, `jog_bend`, `MoveVertical`, `SelectTrackKnob`,
  `beatjump`, `loop_move`): must be `Free`. Steps add up with their sign;
  take and subtract the same way.

The take-and-subtract is not one atomic operation, so a step arriving in
between can be lost. That is harmless for a browse knob; for `jog` consider
adding an atomic `swap` to `ControlHandle`.

## 3. What openDJ's engine defines (copy these)

Per deck `[Channel1]`..`[Channel4]` (OpenCrate: as many decks as it has):

| Key | Kind, default, range | Written by | Read by |
| --- | --- | --- | --- |
| `play` | toggle | controller, UI | player |
| `cue_default` | push | controller | player |
| `volume` | linear 1, 0..1 | controller, UI | mixer |
| `pregain` | centred 1, 0..4 | controller, UI | mixer |
| `rate` | linear 0, -1..1 | controller, UI | player |
| `rateRange` | linear 0.08, 0.01..1 | host | player |
| `rate_dir` | free 1, -1..1 | host | player, scratch code |
| `pfl` | toggle | controller | cue bus |
| `playposition` | linear 0, 0..1 | player (a controller write seeks) | LEDs, scripts |
| `duration` | indicator, seconds | player | scripts |
| `track_loaded` | indicator 0/1 | player | LEDs, scratch code |
| `play_indicator`, `cue_indicator` | indicator 0/1 | player | LEDs |
| `hotcue_N_activate`, `_clear` | push | controller | player |
| `hotcue_N_enabled` | indicator 0/1 | player | LEDs |
| `hotcue_N_status` | indicator: 0 empty, 1 set, 2 active | player | LEDs |
| `loop_in`, `loop_out`, `reloop_toggle`, `loop_halve`, `loop_double` | push | controller | player |
| `loop_enabled` | toggle | player, controller | LEDs |
| `beatloop_N_toggle`, `_enabled` | push / indicator | controller / player | player / LEDs |
| `sync_enabled`, `keylock`, `slip_enabled`, `quantize` | toggle | controller, UI | player |
| `jog` | free, relative | controller | player (pitch bend) |
| `scratch2_enable`, `scratch2` | toggle; free speed (1 = normal) | scripts | player |
| `VuMeter`, `PeakIndicator` | indicator 0..1 | mixer | LEDs |
| `LoadSelectedTrack` | free, counted | controller | library UI |

While `scratch2_enable` is on, the player must play at `scratch2` times normal
speed (can be negative or 0) and ignore `rate`. The scripts' scratch filter
runs inside the controller thread and only needs these two controls, plus
`play`, `rate`, `rateRange`, `rate_dir`, `reverse` and `slip_enabled`.
Playback speed is `1 + rate * rateRange * rate_dir`.

Other groups:

| Control | Kind, default, range |
| --- | --- |
| `[Master],crossfader` | linear 0, -1..1 |
| `[Master],gain` | linear 0.5, 0..1 |
| `[Master],headGain` | linear 0.25, 0..1 |
| `[Master],headMix` | linear -1, -1..1 |
| `[EqualizerRack1_[ChannelN]_Effect1],parameter1..3` (low, mid, high) | centred 1, 0..4 |
| `[EqualizerRack1_[ChannelN]_Effect1],button_parameter1..3` (kills) | toggle |
| `[QuickEffectRack1_[ChannelN]],super1` (filter) | linear 0.5, 0..1 |
| `[Library],MoveVertical` | free, relative |
| `[Library],MoveFocusForward`, `MoveFocusBackward`, `GoToItem` | free, counted |
| `[Browse]...` | resolved per controller to `[BrowseLibrary],move`, `enter`, `back`, `load` etc.; see `browse.rs` |
| `[App],num_decks`, `[App],num_samplers` | indicator; set to what exists |

Mixxx reports loop and cue positions in samples; openDJ uses seconds.

## 4. Controls by how many mappings use them

Counted over all 232 vendored mappings by loading each, pressing and releasing
every bound MIDI message, and collecting the XML bindings plus every control
name the scripts touched. `N` is a number. This is a ranking, not exact usage.

| Priority | Control (mappings using it) |
| --- | --- |
| 1: transport and mixer | play (191), volume (185), crossfader (180), rate (176), cue_default (175), pfl (172), LoadSelectedTrack (158), pregain (142), hotcue_N_activate (141) |
| 2: loops, scratch, LEDs | loop_enabled (136), scratch2_enable (135), track_loaded (128), sync_enabled (121), cue_indicator (117), play_indicator (116), loop_in (115), EQ parameterN (113), slip_enabled (111), jog (110), loop_out (110), keylock (109), scratch2 (109), hotcue_N_clear (107), filter superN (103), headMix (102) |
| 3 | loop_halve (99), effect slot enabled (97), loop_double (92), reverse (91), hotcue_N_enabled (88), effect group_[ChannelN]_enable (83), effect meta (83), rateRange (81), Library MoveVertical (81), num_samplers (76), beatsync (76), quantize (76), SamplerN play (74), playposition (73), beatloop_N_toggle (68), beatloop_activate (67), rate_temp_down/up (67/65), rate_dir (66) |
| 4 | reloop_toggle/exit (62/60), vu_meter (60), GoToItem (60), hotcue_N_status (58), beatlooproll_N_activate (58), MoveFocusBackward/Forward (56/46), back/fwd (55), filterHigh/Mid/Low (53), headGain (52), Master gain (46), Playlist SelectPrev/NextTrack (41/37) |

Plain XML bindings alone (works even if no script is involved), top ten:
crossfader (122), volume (101), cue_default (94), play (90), pfl (88),
pregain (81), LoadSelectedTrack (75), headMix (67), rate (64),
hotcue_N_activate (60).

(`[Controller],deck3`/`deck4` also show up often: the library creates them
itself for two-deck mappings. Effects and samplers can be left out at first:
unknown controls are created as `Free` and do nothing.)

## 5. Starting and stopping

```rust
use opendj_controllers::{Controllers, MappingChoice};

// registry: all controls created already
let controllers = Controllers::start(
    registry.clone(),
    mappings_dir,                  // the bundled res/controllers
    choices,                       // HashMap<device_key, MappingChoice>
    versions,                      // HashMap<mixxx file name, own mapping path>
);
// ... on quit:
controllers.shut_down_within(std::time::Duration::from_secs(2));
```

- `Controllers` is `Send + Sync`, so it can sit in Tauri's managed state.
- `start_with_added` also reads mappings the user added (`added::install`
  copies a `.zip` or `.midi.xml` into that folder; then `reload_mappings()`).
- It spawns its own threads and needs no polling. Persist `choices()` and the
  versions yourself (they are not `serde` types).
- Start it lazily (a setting, or after the first screen): with nothing plugged
  in, its thread still wakes every 100 ms and rescans every second. Each
  connected controller gets a thread waking at least every 10 ms and its own
  QuickJS runtime.
- For a UI list: `ports()` (name, mapping file, running mapping, problem),
  `connected()`, `mappings()`, `set_choice(port, choice)`, `refresh()`.
- On macOS it must be the first thing in the process to open MIDI: CoreMIDI
  delivers plug/unplug notices to that thread's run loop.

## 6. LEDs and screens

Nothing to call. Each controller thread watches control versions (XML
`<outputs>` and script `makeConnection`) and sends the MIDI or HID messages.
The host only has to keep the indicator controls current. LEDs are sent again
1.5 s after loading. Optional, for controllers with screens:
`texts::set_text`, `waves::set_source`, `waves::set_cover_source`.

**Soft takeover is always on** for knobs and faders (`pickup.rs`): after the
host moves a control (UI, track load), the hardware does nothing until it
reaches that value. `pickup::hardware_position(key)` gives where the hardware
is, to show a ghost marker; `pickup::set_scale(device_key, true)` switches a
device to proportional "Scale" mode.

## 7. Matching mappings to ports

`match_mapping(port_name, mappings)`: a mapping that lists `<ports>` matches
only those; otherwise every word of the port name must be in the mapping name
(`DDJ-FLX4` -> "Pioneer DDJ-FLX4"), with model numbers and shortest name
breaking ties. HID devices match by USB vendor and product ID. Choices are
stored by `device_key(port)`: `Auto`, `Off`, `File(name)`, `Own(path)` or
`Instrument`.

Any MIDI port with **no** mapping is still opened, as a keyboard (notes go to
`set_note_sink`, which OpenCrate does not need). This is what makes MIDI learn
see unmapped devices, but on Windows it locks the port against other programs.
Consider changing `plays_instruments` so it only opens while learning.

## 8. MIDI learn

1. `controllers.set_monitor(true); controllers.set_learning(true);` (while
   learning, messages are watched but not acted on).
2. The user picks a function in the UI and moves a control. Poll
   `take_monitored()` -> `Vec<(port, bytes)>`; keep one port's messages from
   the first for which `learn::starts` is true, until `learn::enough` or a
   timeout.
3. `let heard = learn::hear_for(&msgs, "[Channel1],play")` (detects 14-bit
   pairs and endless encoders).
4. Load or create an own mapping (`own::all`, `own::create(dir, name,
   based_on, from)`), call `learn::learn(&mut own.mapping, base, &heard,
   control, label, keep)`, then `own::save`.
5. `set_choice(port, MappingChoice::Own(own::path(dir, &own.id)))`, or
   `set_version(based_on, Some(path))`; `reload(file)` after later edits.
6. `set_learning(false); set_monitor(false);`

Own mappings are JSON files; Mixxx files are never modified.

## 9. Threading and safety rules

- Host and controller threads share only the atomic controls and a few
  `Mutex` globals. Handle reads and writes are lock-free, safe on an audio
  thread. `get`/`create` by name take a lock: do those at setup.
- `Controller` (one device) is not `Send`; only the manager creates them.
- Some state is process-wide (`routing`, `pickup`, `browse`, `texts`,
  `waves`, the MIDI monitor).
- OpenCrate's release profile has `panic = "abort"`: a panic in a controller
  thread closes the app.
- A mapping script stuck in a loop blocks its thread (no QuickJS interrupt
  handler), so quit with `shut_down_within`, not `drop` alone.

## 10. Packaging and loose ends

- Ship `res/controllers` (with `devices/`) as a Tauri resource named
  `controllers`. `default_mappings_dir()` looks in `OPENDJ_CONTROLLERS`, then
  `../Resources/controllers`, `controllers/` beside the executable, then the
  build machine's source tree. Own mappings resolve their base mapping through
  this function, **not** through the folder given to `start`, so both must be
  the same place.
- Patch before release: errors go to `eprintln!` (use `log`); the MIDI client
  and port names and some messages say "openDJ".
- Testing without hardware:
  `OPENDJ_VIRTUAL_MIDI="Pioneer DDJ-400=/tmp/midi"` reads hex lines such as
  `90 0B 7F` from that file or FIFO. `OPENDJ_MIDI_DEBUG=1` logs all traffic.

## 11. Denon hardware

Bundled: DN-HS5500, DN-SC2000, MC3000, MC4000, MC6000MK2, MC7000, Prime 4,
Prime GO, SC Live 4 (and Numark Mixstream Pro).

None bundled for the DN-X1700 mixer or the SC6000 player, and no HID mapping
for them. OpenCrate's own DN-X1700 mapping is in `controllers/` at the
repository root (not yet tried on the mixer). It and any other file there must
be shipped **in the same folder** as `res/controllers`: its script is loaded
after Mixxx's `common-controller-scripts.js` from the mapping's own folder.
The SC6000 still needs MIDI learn or an own mapping. Which messages these two
send over USB has not been checked on hardware.
