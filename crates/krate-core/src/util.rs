//! Small helpers shared across modules.

use std::time::{SystemTime, UNIX_EPOCH};

/// Calendar date and time (UTC) from Unix seconds, without a date library.
/// Uses Howard Hinnant's civil-from-days algorithm.
pub fn utc_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    (year, month, day, h as u32, m as u32, s as u32)
}

/// `YYYY-MM-DD` (UTC), or `None` for non-positive timestamps.
pub fn unix_to_date(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    let (y, m, d, ..) = utc_from_unix(secs);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Seconds since the Unix epoch.
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// This computer's name as the network and the players know it
/// ("Dennis's MacBook Pro"); "OpenCrate" if the system doesn't say.
pub fn computer_name() -> String {
    sysinfo::System::host_name()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "OpenCrate".into())
}

/// A short name for a player's source list, which has little room:
/// "MacBook of Dennis" for "Dennis’s MacBook Pro". Other host names are
/// cut to fit.
pub fn short_computer_name() -> String {
    short_name(&computer_name())
}

fn short_name(host: &str) -> String {
    const MAX: usize = 20;
    let host = host.trim();
    let split = host
        .split_once("’s ")
        .or_else(|| host.split_once("'s "))
        .map(|(owner, device)| (owner.trim(), device.trim()));
    let name = match split {
        Some((owner, device)) if !owner.is_empty() && !device.is_empty() => {
            // "MacBook Pro", "Mac mini", "iMac": the first word says it.
            let kind = device.split_whitespace().next().unwrap_or(device);
            format!("{kind} of {owner}")
        }
        _ => host.to_string(),
    };
    name.chars()
        .take(MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_get_a_short_computer_name() {
        assert_eq!(short_name("Dennis’s MacBook Pro"), "MacBook of Dennis");
        assert_eq!(short_name("Dennis's Mac mini"), "Mac of Dennis");
        assert_eq!(short_name("DESKTOP-4F8K2L"), "DESKTOP-4F8K2L");
        assert_eq!(
            short_name("A very long computer name indeed")
                .chars()
                .count(),
            20
        );
    }

    #[test]
    fn converts_dates_and_times() {
        assert_eq!(unix_to_date(1_728_684_000).as_deref(), Some("2024-10-11"));
        assert_eq!(unix_to_date(0), None);
        assert_eq!(utc_from_unix(951_825_599), (2000, 2, 29, 11, 59, 59));
    }
}
