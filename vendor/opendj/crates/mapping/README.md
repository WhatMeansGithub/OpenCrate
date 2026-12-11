# opendj-mapping

Reads, writes and validates [openDJ Controller Mapping](https://opendj.app/docs/spec/controller-mappings.html)
files: device files (`.opendj-device`), mappings and overrides (`.opendj-mapping`,
version 2, with version 1 read as version 2) and Mixxx `.midi.xml` mappings.

No MIDI, audio or UI code: an app reads a mapping with this crate and runs it
itself.

```rust
use opendj_mapping::{read_file, validate, File};

match read_file("My FLX4.opendj-mapping".as_ref())? {
    File::Mapping(m) => {
        for issue in validate::mapping(&m, None) {
            println!("{issue}");
        }
    }
    File::Device(d) => println!("{} has {} controls", d.name, d.controls.len()),
}
# Ok::<(), String>(())
```

- `Mapping::rows_for(target, when, state)` picks the rows that act, best first, by the spec's rule (most terms wins, last listed on a tie).
- `merge::apply(base, override)` applies a DJ's changes.
- `mixxx::read` / `mixxx::write` convert Mixxx files with nothing lost on the way in; `write` reports what Mixxx can't hold.

Licence: MIT OR Apache-2.0 (this crate only; openDJ is GPL-2.0-or-later).
The spec text and JSON Schemas are CC0-1.0.
