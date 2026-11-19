//! What this computer can do: cores and memory, to size background work
//! (how many songs to analyse at once). Read-only, cheap, cross-platform
//! (`sysinfo` for memory and core counts; macOS also says which cores are
//! the fast ones).

use serde::Serialize;

/// Memory one analysis process uses (measured: ~0.8 GB).
pub const GB_PER_ANALYSIS_WORKER: f64 = 0.8;

/// Memory to leave for everything else when sizing a run by what is free.
const HEADROOM_GB: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hardware {
    /// Fast cores. Apple Silicon: the performance cores. Elsewhere: the
    /// physical cores (a guess: hybrid Intel chips also count their small
    /// cores, and hyper-threads are left out).
    pub fast_cores: usize,
    pub logical_cores: usize,
    /// Installed memory in GB, if known.
    pub memory_gb: Option<f64>,
    /// How many songs to analyse at once by default.
    pub recommended: usize,
    /// The most that makes sense.
    pub max: usize,
}

#[cfg(target_os = "macos")]
fn fast_cores_os() -> Option<usize> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.perflevel0.logicalcpu"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(not(target_os = "macos"))]
fn fast_cores_os() -> Option<usize> {
    None
}

/// The sizing rules, separate from the probing so they can be tested.
/// Measured on 4 fast + 6 efficiency cores and 16 GB: the speed-up stopped
/// around the number of fast cores (4 workers ~2x faster than 1, 8 slower
/// than 1). Memory: a quarter of it by default, half at most.
pub fn size_workers(
    fast_cores: usize,
    logical_cores: usize,
    memory_gb: Option<f64>,
) -> (usize, usize) {
    let by_memory = |share: f64, unknown: usize| {
        memory_gb.map_or(unknown, |gb| {
            ((gb * share / GB_PER_ANALYSIS_WORKER) as usize).max(1)
        })
    };
    let recommended = (fast_cores / 2).max(1).min(by_memory(0.25, 2));
    let max = (fast_cores + 2)
        .min(by_memory(0.5, 4))
        .min(logical_cores.max(1))
        .max(recommended);
    (recommended, max)
}

/// Probe this computer (once is enough: it doesn't change while running).
pub fn detect() -> Hardware {
    let logical_cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let sys = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_memory(sysinfo::MemoryRefreshKind::everything()),
    );
    let memory_gb = Some(sys.total_memory() as f64 / 1_073_741_824.0).filter(|g| *g > 0.0);
    let fast_cores = fast_cores_os()
        .filter(|n| *n > 0)
        .or_else(|| sysinfo::System::physical_core_count().filter(|n| *n > 0))
        .unwrap_or((logical_cores / 2).max(1));
    let (recommended, max) = size_workers(fast_cores, logical_cores, memory_gb);
    Hardware {
        fast_cores,
        logical_cores,
        memory_gb,
        recommended,
        max,
    }
}

/// Memory that is free right now, in GB (None if the system won't say).
pub fn available_memory_gb() -> Option<f64> {
    let sys = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_memory(sysinfo::MemoryRefreshKind::everything()),
    );
    Some(sys.available_memory() as f64 / 1_073_741_824.0).filter(|g| *g > 0.0)
}

/// How many workers fit in the memory that is free now, leaving room for
/// everything else (at least 1: a single worker is always allowed).
pub fn workers_that_fit_now() -> Option<usize> {
    available_memory_gb()
        .map(|gb| (((gb - HEADROOM_GB) / GB_PER_ANALYSIS_WORKER).max(1.0)) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_apple_chip_gets_two_and_at_most_six() {
        // 4 fast cores, 10 logical, 16 GB (the measured machine).
        assert_eq!(size_workers(4, 10, Some(16.0)), (2, 6));
    }

    #[test]
    fn bigger_chips_get_more() {
        // e.g. 12 fast cores, 16 logical, 64 GB.
        let (rec, max) = size_workers(12, 16, Some(64.0));
        assert_eq!(rec, 6);
        assert_eq!(max, 14);
    }

    #[test]
    fn small_memory_holds_it_back() {
        // 8 GB laptop: a quarter is 2 GB -> 2 workers at most by default,
        // half is 4 GB -> 5 at most.
        let (rec, max) = size_workers(4, 8, Some(8.0));
        assert_eq!(rec, 2);
        assert_eq!(max, 5);
        // 4 GB: always at least one.
        assert_eq!(size_workers(2, 4, Some(4.0)).0, 1);
    }

    #[test]
    fn unknown_memory_is_cautious() {
        let (rec, max) = size_workers(8, 16, None);
        assert_eq!(rec, 2);
        assert_eq!(max, 4);
    }

    #[test]
    fn this_computer_gets_a_sane_answer() {
        let h = detect();
        assert!(h.recommended >= 1 && h.max >= h.recommended);
    }
}
