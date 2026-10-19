//! Krate's log file, for bug reports: one line per event, with the time
//! (UTC), level and where it came from. Settings → About copies the end
//! of it.
//!
//! Small on purpose: the file is rotated when it passes [`MAX_BYTES`]
//! (one older file is kept), so it never grows without limit. Code logs
//! through the standard `log` macros (`log::info!`, `log::warn!`, …);
//! credentials and tokens must never be logged.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Result;
use crate::util::utc_from_unix;

/// The log is rotated (to `<name>.1.log`) once it's this big.
pub const MAX_BYTES: u64 = 1024 * 1024;

struct FileLogger {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

/// `2026-10-20 14:03:07.123`
fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let (y, mo, d, h, mi, s) = utc_from_unix(now.as_secs() as i64);
    format!(
        "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{:03}",
        now.subsec_millis()
    )
}

/// The rotated (older) log next to `path`.
fn older(path: &Path) -> PathBuf {
    path.with_extension("1.log")
}

/// Move a full log aside (replacing the older one) so a fresh one starts.
fn rotate_if_full(path: &Path) {
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = fs::rename(path, older(path));
    }
}

fn open(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // Krate's own messages from Info up; libraries only warnings and
        // errors (some are chatty).
        let ours = metadata.target().starts_with("krate");
        metadata.level()
            <= if ours {
                log::Level::Info
            } else {
                log::Level::Warn
            }
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:<5} {}: {}\n",
            timestamp(),
            record.level(),
            record.target(),
            // One event per line, whatever the message holds.
            record.args().to_string().replace('\n', " ⏎ ")
        );
        let Ok(mut guard) = self.file.lock() else {
            return;
        };
        if let Some(f) = guard.as_mut() {
            if f.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
                *guard = None; // close before renaming (Windows)
                rotate_if_full(&self.path);
                *guard = open(&self.path);
            }
        }
        if let Some(f) = guard.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.file.lock()
            && let Some(f) = guard.as_mut()
        {
            let _ = f.flush();
        }
    }
}

/// Start logging to `path` (its folder is created) and record crashes
/// (panics) there too. Call once at startup; later calls do nothing.
pub fn init(path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    rotate_if_full(path);
    let logger = FileLogger {
        path: path.to_path_buf(),
        file: Mutex::new(open(path)),
    };
    if log::set_boxed_logger(Box::new(logger)).is_err() {
        return Ok(()); // already set
    }
    log::set_max_level(log::LevelFilter::Info);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown".into());
        log::error!(target: "krate::panic", "crash: {message}{place}");
        log::logger().flush();
        default_hook(info);
    }));
    Ok(())
}

/// The last `max_bytes` of the log (starting at a whole line), with the
/// older file's end in front when the current one is shorter.
pub fn tail(path: &Path, max_bytes: u64) -> Result<String> {
    log::logger().flush();
    let mut out = Vec::new();
    for p in [older(path), path.to_path_buf()] {
        let Ok(mut f) = File::open(&p) else { continue };
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(max_bytes)))?;
        f.read_to_end(&mut out)?;
    }
    let start = out.len().saturating_sub(max_bytes as usize);
    let mut text = String::from_utf8_lossy(&out[start..]).into_owned();
    if start > 0 || out.len() as u64 > max_bytes {
        if let Some(nl) = text.find('\n') {
            text.drain(..=nl);
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_reads_both_files_from_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("krate.log");
        fs::write(older(&path), "old 1\nold 2\n").unwrap();
        fs::write(&path, "new 1\nnew 2\n").unwrap();
        assert_eq!(tail(&path, 1000).unwrap(), "old 1\nold 2\nnew 1\nnew 2\n");
        assert_eq!(tail(&path, 8).unwrap(), "new 2\n");
    }

    #[test]
    fn full_log_is_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("krate.log");
        fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        rotate_if_full(&path);
        assert!(!path.exists());
        assert!(older(&path).exists());
    }

    #[test]
    fn timestamps_look_right() {
        let t = timestamp();
        assert_eq!(t.len(), 23, "{t}");
        assert_eq!(&t[4..5], "-");
        assert_eq!(&t[19..20], ".");
    }
}
