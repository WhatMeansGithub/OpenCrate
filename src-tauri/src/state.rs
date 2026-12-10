//! Shared app state, error type and helpers used by every feature.

use std::path::PathBuf;
use std::sync::Mutex;

use krate_core::library::Library;
use serde::Serialize;
use tauri::{AppHandle, Manager};

/// Where OpenCrate's data lives this run (chosen once at startup, see
/// `krate_core::datadir`; a change in Settings applies at the next start).
static DATA_LOCATION: std::sync::OnceLock<krate_core::datadir::Resolved> =
    std::sync::OnceLock::new();

pub(crate) fn set_data_location(location: krate_core::datadir::Resolved) {
    let _ = DATA_LOCATION.set(location);
}

/// The data folder of this run: the user's choice, else the standard one.
pub(crate) fn data_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    match DATA_LOCATION.get() {
        Some(l) => Ok(l.folder.clone()),
        None => default_data_dir(app),
    }
}

/// The standard per-user data folder (holds the pointer to a chosen one).
pub(crate) fn default_data_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path()
        .app_data_dir()
        .map_err(|e| CommandError(format!("no app data folder: {e}")))
}

/// Shared app state. `Mutex` because commands run on several threads and
/// a SQLite connection must only be used by one at a time; `lock()` waits
/// for exclusive access and releases it when the guard goes out of scope.
pub struct AppState {
    /// OpenCrate's database was upgraded by a newer version: it's left alone,
    /// `library` is an empty stand-in, and the window asks for an update.
    pub newer_library: bool,
    /// The data folder the user chose can't be used (unplugged drive...):
    /// `library` is an empty stand-in that's never saved, and the window
    /// says why.
    pub data_problem: Option<String>,
    pub library: Mutex<Library>,
    /// The most recently parsed DJ library, so cleanup screens don't
    /// re-read it for every action. Keyed by source and file fingerprint.
    #[allow(clippy::type_complexity)]
    pub parsed: Mutex<
        Option<(
            krate_core::parsers::SourceSpec,
            String,
            std::sync::Arc<krate_core::model::ParsedLibrary>,
        )>,
    >,
    /// Set while a Tidy apply runs: 0 = keep going, 1 = stop, 2 = stop and
    /// undo. Atomics can be shared between threads without a lock.
    pub apply_stop: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// The playback engine, started when the first track is loaded.
    pub engine: Mutex<Option<krate_core::audio::engine::Engine>>,
    /// Per file loaded into a deck: where stored positions sit against the
    /// audio the deck plays. Whatever sends positions to a deck's screen, or
    /// takes them back, converts with this.
    pub deck_timelines: Mutex<std::collections::HashMap<String, krate_core::audio::mp3::Timeline>>,
}

impl AppState {
    /// The timeline of a file a deck has loaded.
    pub fn deck_timeline(&self, location: &str) -> Option<krate_core::audio::mp3::Timeline> {
        self.deck_timelines.lock().ok()?.get(location).copied()
    }
}

/// Errors as the frontend sees them: a plain message. Tauri requires a
/// command's error type to be `Serialize`; every error shown to the user
/// passes through here, so this is also where it's logged.
#[derive(Debug)]
pub struct CommandError(pub(crate) String);

impl Serialize for CommandError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        log::warn!("{}", self.0);
        s.serialize_str(&self.0)
    }
}

/// Lets `?` turn any core error into a `CommandError`.
impl From<krate_core::Error> for CommandError {
    fn from(e: krate_core::Error) -> Self {
        CommandError(e.to_string())
    }
}

pub(crate) type CmdResult<T> = Result<T, CommandError>;

pub(crate) fn locked(state: &AppState) -> CmdResult<std::sync::MutexGuard<'_, Library>> {
    // A poisoned mutex means a thread panicked while holding it; report it
    // instead of panicking again.
    state
        .library
        .lock()
        .map_err(|_| CommandError("library is unavailable after an internal error".into()))
}

/// The album art thumbnail cache, in the system's cache folder (e.g.
/// ~/Library/Caches/app.krate.desktop/artwork); safe to delete any time.
pub(crate) fn artwork_cache(
    app: &AppHandle,
) -> CmdResult<krate_core::audio::artwork_cache::ArtworkCache> {
    app.path()
        .app_cache_dir()
        .map(|d| krate_core::audio::artwork_cache::ArtworkCache::new(d.join("artwork")))
        .map_err(|e| CommandError(format!("no cache folder: {e}")))
}

pub(crate) fn backups_root(app: &AppHandle) -> CmdResult<PathBuf> {
    data_dir(app).map(|d| d.join("backups"))
}

/// Runs blocking work off the main thread (see `import_rekordbox_xml`).
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CommandError(format!("background task failed: {e}")))?
}

pub(crate) fn rbox_running() -> bool {
    krate_core::parsers::rekordbox_db::is_rekordbox_running()
}

pub(crate) fn tag_backups_root(app: &AppHandle) -> CmdResult<PathBuf> {
    data_dir(app).map(|d| d.join("tag-backups"))
}

/// How many backups to keep per library; older ones are pruned after writes.
pub(crate) const BACKUPS_TO_KEEP: usize = 20;

/// The library's tracks with each file once. A library can list the same file
/// more than once (different entries, a re-import); the scans work on files,
/// and the lists on screen are keyed by path, so a repeat would break them.
pub(crate) fn one_per_file<'a>(
    tracks: impl IntoIterator<Item = &'a krate_core::model::Track>,
) -> Vec<&'a krate_core::model::Track> {
    let mut seen = std::collections::HashSet::new();
    tracks
        .into_iter()
        .filter(|t| seen.insert(krate_core::library::tags::path_key(&t.location)))
        .collect()
}

#[cfg(test)]
mod one_per_file_tests {
    use super::one_per_file;
    use krate_core::model::Track;

    fn track(location: &str) -> Track {
        Track {
            location: location.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_file_listed_twice_comes_out_once() {
        let tracks = [track("/m/A.aiff"), track("/m/b.aiff"), track("/m/A.aiff")];
        let out = one_per_file(tracks.iter());
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].location, "/m/A.aiff");
        assert_eq!(out[1].location, "/m/b.aiff");
    }
}
