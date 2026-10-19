//! The computer's battery: charge, whether it's plugged in, and time left.
//! Shown in the window's corner, and used to cap the waveforms' frame rate
//! on battery (Settings → Player & mixer).
//!
//! macOS: parses `pmset -g batt` (the battery menu's own source; cheap to
//! run). Windows: `GetSystemPowerStatus`. Elsewhere: no battery.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Power {
    /// False on computers without a battery (then the rest is meaningless).
    pub has_battery: bool,
    /// Charge in percent (0-100).
    pub percent: u8,
    /// Running on the power adapter.
    pub plugged_in: bool,
    /// The battery is charging (plugged in and not full / held).
    pub charging: bool,
    /// Minutes until empty (on battery) or full (charging), if known.
    pub minutes_left: Option<u32>,
    /// Plugged in and full.
    pub charged: bool,
}

impl Power {
    const NONE: Power = Power {
        has_battery: false,
        percent: 0,
        plugged_in: true,
        charging: false,
        minutes_left: None,
        charged: false,
    };
}

/// The battery's state right now.
pub fn status() -> Power {
    platform_status()
}

#[cfg(target_os = "macos")]
fn platform_status() -> Power {
    std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| parse_pmset(&s))
        .unwrap_or(Power::NONE)
}

#[cfg(windows)]
fn platform_status() -> Power {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: GetSystemPowerStatus fills the struct we hand it; a zeroed
    // struct is a valid starting value.
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return Power::NONE;
    }
    // BatteryFlag 128 = no battery, 255 = unknown.
    if s.BatteryFlag & 128 != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return Power::NONE;
    }
    let plugged_in = s.ACLineStatus == 1;
    let charging = s.BatteryFlag & 8 != 0;
    Power {
        has_battery: true,
        percent: s.BatteryLifePercent,
        plugged_in,
        charging,
        charged: plugged_in && !charging && s.BatteryLifePercent >= 99,
        // u32::MAX = unknown; Windows only estimates while discharging.
        minutes_left: (!plugged_in && s.BatteryLifeTime != u32::MAX)
            .then_some(s.BatteryLifeTime / 60),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn platform_status() -> Power {
    Power::NONE
}

/// Parse `pmset -g batt`, e.g.
/// ```text
/// Now drawing from 'Battery Power'
///  -InternalBattery-0 (id=1234)<TAB>87%; discharging; 3:12 remaining present: true
/// ```
/// None when there's no internal battery.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_pmset(out: &str) -> Option<Power> {
    let plugged_in = out.contains("'AC Power'");
    let line = out.lines().find(|l| l.contains("InternalBattery"))?;
    let fields: Vec<&str> = line.split('\t').nth(1)?.split(';').map(str::trim).collect();
    let percent: u8 = fields.first()?.trim_end_matches('%').parse().ok()?;
    let state = fields.get(1).copied().unwrap_or("");
    let charging = state == "charging" || state == "finishing charge";
    let charged = plugged_in && (state == "charged" || (!charging && percent >= 99));
    // "3:12 remaining"; "(no estimate)" or "0:00 remaining" when unknown.
    let minutes_left = fields.get(2).and_then(|f| {
        let (h, m) = f.split_whitespace().next()?.split_once(':')?;
        let minutes = h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?;
        (minutes > 0).then_some(minutes)
    });
    Some(Power {
        has_battery: true,
        percent: percent.min(100),
        plugged_in,
        charging,
        minutes_left: if charging || !plugged_in {
            minutes_left
        } else {
            None
        },
        charged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pmset() {
        let on_battery = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t87%; discharging; 3:12 remaining present: true\n";
        assert_eq!(
            parse_pmset(on_battery),
            Some(Power {
                has_battery: true,
                percent: 87,
                plugged_in: false,
                charging: false,
                minutes_left: Some(192),
                charged: false,
            })
        );
        let charging = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t40%; charging; 1:05 remaining present: true\n";
        let p = parse_pmset(charging).unwrap();
        assert!(p.plugged_in && p.charging);
        assert_eq!(p.minutes_left, Some(65));
        let held = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t80%; AC attached; not charging present: true\n";
        let p = parse_pmset(held).unwrap();
        assert!(p.plugged_in && !p.charging && !p.charged, "held at 80 %");
        assert_eq!(p.minutes_left, None);
        let full = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n";
        assert!(parse_pmset(full).unwrap().charged);
        let estimating = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t99%; discharging; (no estimate) present: true\n";
        assert_eq!(parse_pmset(estimating).unwrap().minutes_left, None);
        assert_eq!(parse_pmset("Now drawing from 'AC Power'\n"), None);
    }
}
