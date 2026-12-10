//! OpenCrate (not part of openDJ), GPL-3.0: our own Denon DN-X1700 mapping
//! (`controllers/` at the repository root) moves the decks' controls and
//! lights the mixer's CUE buttons and meters. The MIDI numbers expected here
//! are the owner's manual's (`docs/design/dn-x1700.md`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use opendj_control::{Behavior, ConfigKey, ControlRegistry};
use opendj_controllers::{all_mappings, default_mappings_dir, match_mapping, Controller, Mapping};

const FILE: &str = "Denon DN-X1700.midi.xml";

/// Our folder beside Mixxx's common script, as the packaged app has them.
fn packaged(test: &str) -> PathBuf {
    let ours = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../controllers");
    let dir = std::env::temp_dir().join(format!("krate-x1700-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for file in std::fs::read_dir(ours).unwrap().flatten() {
        std::fs::copy(file.path(), dir.join(file.file_name())).unwrap();
    }
    let common = "common-controller-scripts.js";
    std::fs::copy(
        default_mappings_dir().unwrap().join(common),
        dir.join(common),
    )
    .unwrap();
    dir
}

/// The controls OpenCrate has to create before starting controllers.
fn registry() -> Arc<ControlRegistry> {
    let reg = ControlRegistry::new();
    for deck in ["[Channel1]", "[Channel2]"] {
        reg.create(deck, "volume", 1.0, 0.0, 1.0, Behavior::Linear);
        reg.toggle(deck, "pfl");
        reg.indicator(deck, "VuMeter", 1.0);
        reg.indicator(deck, "PeakIndicator", 1.0);
        for (alias, target) in [("vu_meter", "VuMeter"), ("peak_indicator", "PeakIndicator")] {
            reg.insert_alias(ConfigKey::new(deck, alias), ConfigKey::new(deck, target));
        }
        for band in ["parameter1", "parameter2", "parameter3"] {
            let eq = format!("[EqualizerRack1_{deck}_Effect1]");
            reg.create(&eq, band, 1.0, 0.0, 4.0, Behavior::CenteredOnDefault);
        }
    }
    reg.create("[Master]", "crossfader", 0.0, -1.0, 1.0, Behavior::Linear);
    reg
}

fn load(test: &str) -> (Arc<ControlRegistry>, Controller) {
    let dir = packaged(test);
    let mapping = Mapping::load(&dir.join(FILE)).unwrap();
    let reg = registry();
    let mut c = Controller::new("DN-X1700 Port 1", mapping, reg.clone()).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(c.errors(), Vec::<String>::new());
    c.take_output();
    (reg, c)
}

fn value(reg: &ControlRegistry, group: &str, key: &str) -> f64 {
    reg.get(group, key).unwrap().get()
}

/// What the controller sends after the app changed something.
fn sent(c: &mut Controller) -> Vec<Vec<u8>> {
    c.poll(Instant::now());
    c.take_output()
}

#[test]
fn the_mixers_port_picks_this_mapping() {
    let dir = packaged("match");
    let mut mappings = all_mappings(&default_mappings_dir().unwrap(), Some(&dir));
    mappings.sort();
    // The USB product name, as macOS shows it with its two MIDI ports.
    for port in [
        "DN-X1700",
        "DN-X1700 Port 1",
        "DN-X1700 Port 2",
        "Denon DJ DN-X1700",
    ] {
        let found = match_mapping(port, &mappings).unwrap_or_else(|| panic!("{port}"));
        assert_eq!(found, dir.join(FILE), "{port}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn faders_eq_crossfader_and_cue_move_the_decks() {
    let (reg, mut c) = load("input");
    // (mixer channel, deck, EQ high/mid/low CCs, fader CC, CUE note)
    let strips = [
        ("[Channel1]", [0x02, 0x03, 0x04], 0x05, 0x03),
        ("[Channel2]", [0x08, 0x09, 0x0A], 0x0B, 0x07),
    ];
    for (deck, eq_ccs, fader, cue) in strips {
        // Knobs and faders pick up from where the app is: start there.
        c.receive(&[0xB0, fader, 0x7F]);
        c.receive(&[0xB0, fader, 0x00]);
        assert_eq!(value(&reg, deck, "volume"), 0.0, "{deck}");

        let eq = format!("[EqualizerRack1_{deck}_Effect1]");
        for (cc, band) in eq_ccs
            .into_iter()
            .zip(["parameter3", "parameter2", "parameter1"])
        {
            c.receive(&[0xB0, cc, 0x40]);
            assert_eq!(value(&reg, &eq, band), 1.0, "{deck} {band}");
            c.receive(&[0xB0, cc, 0x7F]);
            assert_eq!(value(&reg, &eq, band), 4.0, "{deck} {band}");
            c.receive(&[0xB0, cc, 0x00]);
            assert_eq!(value(&reg, &eq, band), 0.0, "{deck} {band}");
        }

        // Press toggles, release does nothing, the next press toggles back.
        c.receive(&[0x90, cue, 0x40]);
        c.receive(&[0x80, cue, 0x00]);
        assert_eq!(value(&reg, deck, "pfl"), 1.0, "{deck}");
        c.receive(&[0x90, cue, 0x40]);
        c.receive(&[0x80, cue, 0x00]);
        assert_eq!(value(&reg, deck, "pfl"), 0.0, "{deck}");
    }
    for (midi, expected) in [(0x00, -1.0), (0x40, 0.0), (0x7F, 1.0)] {
        c.receive(&[0xB0, 0x16, midi]);
        assert_eq!(value(&reg, "[Master]", "crossfader"), expected);
    }
    // Mixer channels 3 and 4 are left alone.
    for cc in [0x10, 0x15] {
        c.receive(&[0xB0, cc, 0x00]);
    }
    c.receive(&[0x90, 0x0B, 0x40]);
    c.receive(&[0x90, 0x0F, 0x40]);
    for deck in ["[Channel1]", "[Channel2]"] {
        assert_eq!(value(&reg, deck, "volume"), 0.0);
        assert_eq!(value(&reg, deck, "pfl"), 0.0);
    }
    assert_eq!(c.errors(), Vec::<String>::new());
}

#[test]
fn cue_lights_and_meters_follow_the_decks() {
    let (reg, mut c) = load("lights");
    for (deck, cue, meter, peak) in [
        ("[Channel1]", 0x45, 0x01, 0x10),
        ("[Channel2]", 0x4B, 0x11, 0x20),
    ] {
        let pfl = reg.get(deck, "pfl").unwrap();
        // On, off and on again each reach the mixer.
        for (on, cc) in [(true, 0x50), (false, 0x51), (true, 0x50)] {
            pfl.set_bool(on);
            assert_eq!(sent(&mut c), vec![vec![0xB0, cc, cue]], "{deck}");
        }

        let vu = reg.get(deck, "VuMeter").unwrap();
        vu.set(1.0);
        let all: Vec<_> = (0..15).map(|i| vec![0xB0, 0x50, meter + i]).collect();
        assert_eq!(sent(&mut c), all, "{deck}");
        // Half: 8 of the 15 segments stay, only the others are sent.
        vu.set(0.5);
        let top: Vec<_> = (8..15).map(|i| vec![0xB0, 0x51, meter + i]).collect();
        assert_eq!(sent(&mut c), top, "{deck}");

        reg.get(deck, "PeakIndicator").unwrap().set(1.0);
        assert_eq!(sent(&mut c), vec![vec![0xB0, 0x50, peak]], "{deck}");
    }

    // Switching a layer on sends that channel's lights again, all 17.
    c.receive(&[0xB0, 0x46, 0x7F]);
    let again = sent(&mut c);
    assert_eq!(again.len(), 17, "{again:?}");
    assert!(again.contains(&vec![0xB0, 0x50, 0x45]));
    assert!(again.contains(&vec![0xB0, 0x50, 0x10]));

    // Closing turns off what is lit.
    c.shutdown();
    let off = c.take_output();
    for led in [0x45, 0x4B, 0x01, 0x11, 0x10, 0x20] {
        assert!(off.contains(&vec![0xB0, 0x51, led]), "{led:#04X}: {off:?}");
    }
    assert_eq!(c.errors(), Vec::<String>::new());
}

#[test]
fn a_fader_does_not_jump_after_its_layer_was_off() {
    let (reg, mut c) = load("layer");
    c.receive(&[0xB0, 0x05, 0x7F]);
    c.receive(&[0xB0, 0x05, 0x40]);
    assert_eq!(value(&reg, "[Channel1]", "volume"), 0.5);
    // Layer off, the fader is pulled down unheard, layer on again.
    c.receive(&[0xB0, 0x46, 0x00]);
    c.receive(&[0xB0, 0x46, 0x7F]);
    c.receive(&[0xB0, 0x05, 0x10]);
    assert_eq!(value(&reg, "[Channel1]", "volume"), 0.5);
    // Once it passes the app's value it takes over.
    c.receive(&[0xB0, 0x05, 0x60]);
    assert!(value(&reg, "[Channel1]", "volume") > 0.7);
}
