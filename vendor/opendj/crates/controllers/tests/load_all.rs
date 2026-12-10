//! OpenCrate: the tests of openDJ's `mappings.rs` and `hid.rs` that don't
//! need its audio engine (not vendored): every bundled mapping loads and
//! takes its messages against an empty control registry. Adapted from
//! openDJ, GPL-2.0-or-later.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use opendj_control::ControlRegistry;
use opendj_controllers::hid::{self, Io};
use opendj_controllers::{default_mappings_dir, list_mappings, Controller, Mapping};

/// A device that answers every report request with zeros and keeps what it
/// is sent. Input reports are as long as the S4 MK3's longest; feature
/// reports (calibration data, on the S2 MK1 and Z1) are 32 bytes, as theirs.
#[derive(Default)]
struct FakeDevice {
    feature_sent: RefCell<Vec<Vec<u8>>>,
}

impl Io for FakeDevice {
    fn write(&self, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn send_feature(&self, report: &[u8]) -> Result<(), String> {
        self.feature_sent.borrow_mut().push(report.to_vec());
        Ok(())
    }
    fn get_input(&self, _: u8) -> Option<Vec<u8>> {
        Some(vec![0; REPORT - 1])
    }
    fn get_feature(&self, _: u8) -> Option<Vec<u8>> {
        Some(vec![0; 32])
    }
}

/// The length of the input reports fed in, with the ID.
const REPORT: usize = 128;

fn load_hid(file: &str) -> Controller {
    let path = default_mappings_dir().unwrap().join(file);
    let mapping = Mapping::load(&path).unwrap();
    assert!(mapping.is_hid(), "{file}");
    let device = Rc::new(FakeDevice::default());
    Controller::new_hid("test", mapping, ControlRegistry::new(), device)
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// Lets timers and connections run for a while.
fn settle(c: &mut Controller, ms: u64) {
    let start = Instant::now();
    for i in 0..=ms {
        c.poll(start + Duration::from_millis(i));
    }
}

#[test]
fn every_bundled_mapping_loads_and_takes_its_messages() {
    let dir = default_mappings_dir().unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.to_string_lossy();
            name.ends_with(".midi.xml") || name.ends_with(".opendj-mapping")
        })
        .collect();
    files.sort();
    assert_eq!(
        list_mappings(&dir).len(),
        files.len(),
        "every mapping is listed"
    );
    for path in files {
        let mapping = Mapping::load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for s in &mapping.scripts {
            assert!(
                s.path.exists(),
                "{}: missing {}",
                path.display(),
                s.path.display()
            );
        }
        let messages: Vec<(u8, u8)> = mapping.inputs.keys().copied().collect();
        let reg = ControlRegistry::new();
        let mut c = Controller::new("test", mapping, reg)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // Some of Mixxx's mappings have script errors of their own; what
        // matters here is that nothing they do takes the host down.
        let start = Instant::now();
        for (i, &(status, control)) in messages.iter().enumerate() {
            for value in [0x7F, 0x00] {
                c.receive(&[status, control, value]);
            }
            c.poll(start + Duration::from_millis(i as u64));
        }
        settle(&mut c, 100);
        c.shutdown();
    }
}

/// A one-off mapping with its own script, in a fresh folder.
fn scripted(name: &str, xml_controls: &str, script: &str) -> (Arc<ControlRegistry>, Controller) {
    let dir = std::env::temp_dir().join(format!("opendj-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let common = "common-controller-scripts.js";
    std::fs::copy(
        default_mappings_dir().unwrap().join(common),
        dir.join(common),
    )
    .unwrap();
    std::fs::write(dir.join("test.js"), script).unwrap();
    let xml = format!(
        r#"<MixxxControllerPreset><info><name>{name}</name></info><controller>
        <scriptfiles><file filename="test.js" functionprefix="T"/></scriptfiles>
        <controls>{xml_controls}</controls><outputs/></controller></MixxxControllerPreset>"#
    );
    let mapping = Mapping::parse(&xml, &dir).unwrap();
    let reg = ControlRegistry::new();
    let c = Controller::new("test", mapping, reg.clone()).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    (reg, c)
}

#[test]
fn trigger_runs_connections_after_the_script_returns() {
    // As in Mixxx, where engine.trigger is queued: callbacks may use what
    // init sets up after triggering.
    let (_reg, c) = scripted(
        "trigger",
        "",
        r#"var T = {};
        T.init = function() {
            engine.makeConnection("[Channel1]", "play", function(v) { T.lights.push(v); });
            engine.trigger("[Channel1]", "play");
            T.lights = [];
        };"#,
    );
    assert_eq!(c.errors(), Vec::<String>::new());
}

#[test]
fn input_handlers_get_their_messages() {
    let (reg, mut c) = scripted(
        "inputhandler",
        r#"<control><group>[Channel1]</group><key>T.stop</key><status>0x90</status>
        <midino>0x01</midino><options><script-binding/></options></control>"#,
        r#"var T = {};
        T.init = function() {
            T.handler = midi.makeInputHandler(0x91, 0x10, function(channel, control, value, status) {
                engine.setValue("[Channel1]", "pregain", channel + control / 100 + value / 1000);
            });
        };
        T.stop = function() { T.handler.disconnect(); };"#,
    );
    c.receive(&[0x91, 0x10, 0x05]);
    assert!((get(&reg, "[Channel1]", "pregain") - 1.165).abs() < 1e-9);
    // Disconnected, it gets nothing more.
    c.receive(&[0x90, 0x01, 0x7F]);
    reg.get("[Channel1]", "pregain").unwrap().set(1.0);
    c.receive(&[0x91, 0x10, 0x7F]);
    assert_eq!(get(&reg, "[Channel1]", "pregain"), 1.0);
    assert_eq!(c.errors(), Vec::<String>::new());
}

#[test]
fn every_bundled_hid_mapping_loads_and_takes_reports() {
    let dir = default_mappings_dir().unwrap();
    let mappings = hid::list_mappings(&dir);
    assert!(mappings.len() >= 9, "{}", mappings.len());
    let mut failures = Vec::new();
    for (name, path, _) in mappings {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut c = load_hid(&file);
        settle(&mut c, 50);
        let _ = c.take_reports();
        // Every report ID with all bits clear, then all set, as if every
        // button were pressed and every fader at the top.
        for id in 0..=0x05u8 {
            for fill in [0x00u8, 0xFF, 0x00] {
                let mut report = vec![fill; REPORT];
                report[0] = id;
                c.receive_report(&report);
                c.poll(Instant::now());
            }
        }
        settle(&mut c, 50);
        let _ = c.take_reports();
        c.shutdown();
        // Mixxx's F1 script calls a shutdown function it doesn't have.
        let errors: Vec<String> = c
            .errors()
            .into_iter()
            .filter(|e| !e.starts_with("KontrolF1.shutdown(): not a function"))
            .collect();
        if !errors.is_empty() {
            failures.push(format!("{name}: {errors:#?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn get(reg: &ControlRegistry, group: &str, key: &str) -> f64 {
    reg.get(group, key)
        .unwrap_or_else(|| panic!("{group},{key} missing"))
        .get()
}
