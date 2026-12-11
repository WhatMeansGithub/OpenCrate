//! Watching for changes: the automatic backup, and what each library's mark
//! in the sidebar should say.
//!
//! A background thread looks every [`TICK`]. Looking is cheap (file sizes and
//! times); the music files are walked and OpenCrate's database is read only
//! when something moved. Choosing a destination is enough for the libraries;
//! music joins once the user has backed it up by hand. An automatic backup starts at app start if something
//! is waiting, else after [`QUIET`] without further changes, so it doesn't
//! run during or right after every edit. If it fails (offline, drive
//! unplugged, module missing) it waits for the next start or a manual backup.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use krate_core::cloud::backup::{Choices, Kind};
use krate_core::cloud::services::Service;
use krate_core::cloud::{Destination, ROOT};
use krate_core::convert::engine_dj::is_engine_running;
use krate_core::library::signature::{self, MusicFiles};
use krate_core::model::SourceKind;
use krate_core::parsers::fingerprint;
use krate_core::parsers::traktor_nml::is_traktor_running;
use krate_core::{apps, datadir};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::state::{self, Found, Mark};
use super::*;

/// Setting: "0" turns automatic backups off (on by default). Development
/// builds have their own, off unless it is "1": their database starts as a
/// copy of the installed app's, destination included, and they must not
/// upload to or prune the user's real backups on their own.
const AUTO_KEY: &str = if cfg!(debug_assertions) {
    "cloud_auto_dev"
} else {
    "cloud_auto"
};
/// Settings that don't count as a change to OpenCrate's library.
const NOT_CHANGES: &[&str] = &["cloud\\_%", crate::window_state::KEY];

const FIRST_LOOK: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_secs(20);
/// How long nothing may change before an automatic backup starts.
const QUIET: Duration = Duration::from_secs(5 * 60);
/// Music edited outside any library is noticed at least this often.
const MUSIC_EVERY: Duration = Duration::from_secs(15 * 60);

/// An automatic backup is running; its stop button; and whether a manual
/// task asked it to make way.
pub static RUNNING: AtomicBool = AtomicBool::new(false);
pub static STOP: AtomicBool = AtomicBool::new(false);
pub static PREEMPTED: AtomicBool = AtomicBool::new(false);
/// Why automatic backups are waiting for the next start ("" = they aren't).
static GAVE_UP: Mutex<String> = Mutex::new(String::new());

#[derive(Default)]
struct Cache {
    /// OpenCrate's database file as last read, and its content's digest.
    database: Option<(String, String)>,
    /// The music files, with when and for which library fingerprints they
    /// were looked up.
    music: Option<(Vec<String>, Instant, MusicFiles)>,
    /// Files iCloud hasn't uploaded (`None`: not looked yet).
    not_uploaded: Option<usize>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    database: None,
    music: None,
    not_uploaded: None,
});

/// A poisoned lock only means a thread panicked while holding it; the cache
/// is just a cache, so keep using it.
fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn gave_up(why: String) {
    if let Ok(mut slot) = GAVE_UP.lock() {
        *slot = why;
    }
}

fn why_gave_up() -> String {
    GAVE_UP.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Something about the destination or its backups changed.
pub fn changed(app: &AppHandle) {
    cache().not_uploaded = None;
    let _ = app.emit("cloud-status-changed", ());
}

pub fn auto_on(lib: &Library) -> bool {
    let set = lib.setting(AUTO_KEY).ok().flatten();
    match set.as_deref() {
        Some(value) => value != "0",
        None => !cfg!(debug_assertions),
    }
}

#[tauri::command]
pub fn cloud_set_auto(app: AppHandle, on: bool) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    locked(&state)?.set_setting(AUTO_KEY, if on { "1" } else { "0" })?;
    log::info!("automatic cloud backup {}", if on { "on" } else { "off" });
    gave_up(String::new());
    changed(&app);
    Ok(())
}

/// The music files of the libraries on this computer. Walks them all.
pub fn music_now(app: &AppHandle) -> CmdResult<MusicFiles> {
    let locations = locked(&app.state::<AppState>())?.music_locations()?;
    Ok(signature::music_files(&locations))
}

/// Keep a fresh walk of the music files (`libraries`: what else was found at
/// the same moment), so the next look doesn't compare with an older one.
pub(super) fn remember_music(libraries: &[Found], music: MusicFiles) {
    let prints = prints_of(libraries);
    cache().music = Some((prints, Instant::now(), music));
}

fn prints_of(found: &[Found]) -> Vec<String> {
    found
        .iter()
        .filter(|f| f.kind != Kind::Music)
        .map(|f| f.fingerprint.clone())
        .collect()
}

/// OpenCrate's database: read again only when the file moved.
fn database_print(db: &Path) -> CmdResult<String> {
    let file = fingerprint(SourceKind::RekordboxDb, db).unwrap_or_default();
    if let Some((seen, print)) = &cache().database
        && *seen == file
    {
        return Ok(print.clone());
    }
    let print = signature::content_signature(db, NOT_CHANGES)?;
    cache().database = Some((file, print.clone()));
    Ok(print)
}

/// What is ticked and on this computer, with its fingerprint; the music
/// files are the caller's (`None`: leave them out).
pub(super) fn found(
    include: &Choices,
    libraries: &DjLibraries,
    db: &Path,
    music: Option<&MusicFiles>,
) -> CmdResult<Vec<Found>> {
    let mut out = Vec::new();
    let mut add = |kind, source: String, print: Option<String>| {
        if let Some(fingerprint) = print {
            out.push(Found {
                kind,
                source,
                fingerprint,
            });
        }
    };
    let shown = |p: &Path| p.display().to_string();
    if include.opencrate {
        add(Kind::Opencrate, shown(db), Some(database_print(db)?));
    }
    let rekordbox = libraries
        .rekordbox
        .as_deref()
        .and_then(|p| fingerprint(SourceKind::RekordboxDb, p));
    if let Some(path) = &libraries.rekordbox
        && include.rekordbox
    {
        add(Kind::RekordboxDb, shown(path), rekordbox.clone());
    }
    // Rekordbox writes its database whenever it analyses or edits a song, so
    // the analysis files need no walk of their own.
    if let Some(path) = &libraries.analysis
        && include.analysis
    {
        add(Kind::RekordboxAnalysis, shown(path), rekordbox);
    }
    if let Some(path) = &libraries.engine
        && include.engine
    {
        add(
            Kind::EngineDj,
            shown(path),
            fingerprint(SourceKind::EngineDj, path),
        );
    }
    if let Some(path) = &libraries.traktor
        && include.traktor
    {
        add(
            Kind::Traktor,
            shown(path),
            fingerprint(SourceKind::TraktorNml, path),
        );
    }
    if let Some(music) = music
        && include.music
        && !music.files.is_empty()
    {
        add(Kind::Music, String::new(), Some(music.signature.clone()));
    }
    Ok(out)
}

struct Now {
    destination: Destination,
    device_id: String,
    include: Choices,
    auto: bool,
    found: Vec<Found>,
    /// Music is ticked but hasn't been looked up yet, so nothing may be
    /// called "backed up".
    music_unknown: bool,
    db: &'static PathBuf,
}

/// How things are now (`None`: no destination chosen). With `look_for_music`
/// the music files are walked if what we know is old.
fn now(app: &AppHandle, look_for_music: bool) -> CmdResult<Option<Now>> {
    let state = app.state::<AppState>();
    let db = database(&state)?;
    let (destination, include, auto, libraries, device_id) = {
        let mut lib = locked(&state)?;
        let Some(destination) = destination(&lib)? else {
            return Ok(None);
        };
        let (id, _) = device(&mut lib)?;
        (
            destination,
            choices(&lib)?,
            auto_on(&lib),
            dj_libraries(&lib)?,
            id,
        )
    };
    let mut found = found(&include, &libraries, db, None)?;
    let mut music_unknown = false;
    if include.music {
        let prints = prints_of(&found);
        let old = cache()
            .music
            .as_ref()
            .is_none_or(|(of, when, _)| *of != prints || when.elapsed() > MUSIC_EVERY);
        if old && look_for_music {
            // Not under the cache's lock: this can take a while.
            let music = music_now(app)?;
            cache().music = Some((prints, Instant::now(), music));
        }
        match &cache().music {
            Some((_, _, music)) if !music.files.is_empty() => found.push(Found {
                kind: Kind::Music,
                source: String::new(),
                fingerprint: music.signature.clone(),
            }),
            Some(_) => {}
            None => music_unknown = true,
        }
    }
    Ok(Some(Now {
        destination,
        device_id,
        include,
        auto,
        found,
        music_unknown,
        db,
    }))
}

/// How many files of this computer's backups iCloud hasn't uploaded (0 for
/// a destination that isn't in iCloud).
pub(super) fn waiting_for_icloud(destination: &Destination, device_id: &str) -> usize {
    let Destination::Folder { path } = destination else {
        return 0;
    };
    let folder = path.join(ROOT).join("backups").join(device_id);
    crate::icloud::not_uploaded(&folder).unwrap_or(0)
}

/// Ask macOS how far iCloud is, while that isn't known to be done.
fn check_uploaded(now: &Now) -> bool {
    let before = cache().not_uploaded;
    if before == Some(0) {
        return false;
    }
    let waiting = waiting_for_icloud(&now.destination, &now.device_id);
    cache().not_uploaded = Some(waiting);
    before != Some(waiting)
}

#[derive(Serialize)]
pub struct LibraryStatus {
    source_id: i64,
    mark: Mark,
    /// When it was last backed up (Unix seconds).
    at: Option<i64>,
    /// The rest of the tooltip.
    detail: String,
}

#[derive(Serialize, Default)]
pub struct CloudStatus {
    auto: bool,
    /// Music was backed up to this destination before.
    music_backed_up: bool,
    libraries: Vec<LibraryStatus>,
    /// Things worth saying on the Cloud settings page.
    notes: Vec<String>,
}

fn kind_of(source: SourceKind) -> Option<Kind> {
    match source {
        SourceKind::RekordboxDb => Some(Kind::RekordboxDb),
        SourceKind::EngineDj => Some(Kind::EngineDj),
        SourceKind::TraktorNml => Some(Kind::Traktor),
        SourceKind::OpenCrate => Some(Kind::Opencrate),
        // XML exports and USB sticks aren't backed up.
        _ => None,
    }
}

/// The DJ app that must be closed before `kind` can be backed up, if it's
/// open now.
pub(super) fn open_app(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::RekordboxDb | Kind::RekordboxAnalysis if rbox_running() => Some("Rekordbox"),
        Kind::EngineDj if is_engine_running() => Some("Engine DJ"),
        Kind::Traktor if is_traktor_running() => Some("Traktor"),
        _ => None,
    }
}

fn iclouds_waiting(n: usize) -> String {
    let files = if n == 1 { "file" } else { "files" };
    format!(
        "iCloud hasn't uploaded {n} {files} yet. If this stays, check that your iCloud storage isn't full."
    )
}

fn status(app: &AppHandle) -> CmdResult<CloudStatus> {
    let Some(now) = now(app, false)? else {
        return Ok(CloudStatus::default());
    };
    let sources = locked(&app.state::<AppState>())?.sources()?;
    let saved = state::load(now.db).filter(|s| s.destination == now.destination);
    let running = RUNNING.load(Ordering::Relaxed) || MANUAL.load(Ordering::Relaxed);
    // Never claim "backed up" without having asked.
    if cache().not_uploaded.is_none() {
        check_uploaded(&now);
    }
    let not_uploaded = cache().not_uploaded.unwrap_or(0);
    let gave_up = why_gave_up();

    // Where "backed up" leaves the files.
    let reached = match &now.destination {
        Destination::Rclone { remote } => format!(
            "Uploaded to {}.",
            Service::from_remote(remote).map_or("the cloud", Service::place)
        ),
        Destination::Folder { path } => match datadir::synced_service(path) {
            Some("iCloud Drive") => "Uploaded to iCloud Drive.".to_string(),
            Some(service) => format!("Copied into the folder; {service} uploads it from there."),
            None => "Copied into the folder.".to_string(),
        },
    };

    // A folder's backups can be removed by hand: look that they're there.
    let still_there = |id: &str| match &now.destination {
        Destination::Folder { path } => {
            let dir = path.join(ROOT).join("backups").join(id);
            // The second name: iCloud's "only online" placeholder.
            dir.join("manifest.json").exists() || dir.join(".manifest.json.icloud").exists()
        }
        Destination::Rclone { .. } => true,
    };

    let mut libraries = Vec::new();
    for source in &sources {
        let Some(kind) = kind_of(source.kind) else {
            continue;
        };
        // Only the library the backup takes, not another one of the same app.
        let taken = now.found.iter().any(|f| {
            f.kind == kind && (kind == Kind::Opencrate || apps::same_path(&f.source, &source.path))
        });
        let part = saved.as_ref().and_then(|s| s.saved(kind));
        if !taken
            || part.is_some_and(|p| !still_there(&p.backup_id))
            || (part.is_some() && now.music_unknown)
        {
            continue;
        }
        let Some(mark) = state::mark(saved.as_ref(), &now.found, kind, running, not_uploaded)
        else {
            continue;
        };
        let detail = match mark {
            Mark::Ok if now.include.music => reached.clone(),
            Mark::Ok => format!("{reached} Music files aren't included."),
            Mark::Uploading => "Backing up…".to_string(),
            Mark::NotUploaded => iclouds_waiting(not_uploaded),
            Mark::Waiting => {
                let music_by_hand = saved.as_ref().is_some_and(|s| s.music_by_hand);
                let warnings = saved.as_ref().map(|s| s.warnings.join(" "));
                if let Some(app_name) = open_app(kind) {
                    format!("Close {app_name} so it can be backed up.")
                } else if !now.auto || (now.include.music && !music_by_hand) {
                    "Press Back up now in Settings → Cloud.".to_string()
                } else if !gave_up.is_empty() {
                    "The automatic backup didn't finish. It's tried again at the next start, or press Back up now."
                        .to_string()
                } else if let Some(w) = warnings.filter(|w| !w.is_empty()) {
                    w
                } else {
                    "It's backed up automatically after a few quiet minutes.".to_string()
                }
            }
        };
        libraries.push(LibraryStatus {
            source_id: source.id,
            mark,
            at: part.map(|p| p.at),
            detail,
        });
    }

    let mut notes = Vec::new();
    if let Some(saved) = &saved {
        notes.extend(saved.warnings.iter().cloned());
    }
    if not_uploaded > 0 {
        notes.push(iclouds_waiting(not_uploaded));
    }
    if now.auto && !gave_up.is_empty() {
        notes.push(format!(
            "The last automatic backup didn't finish ({gave_up}). It's tried again at the next start."
        ));
    }
    Ok(CloudStatus {
        auto: now.auto,
        music_backed_up: saved
            .as_ref()
            .and_then(|s| s.saved(Kind::Music))
            .is_some_and(|p| !p.incomplete),
        libraries,
        notes,
    })
}

#[tauri::command]
pub async fn cloud_status(app: AppHandle) -> CmdResult<CloudStatus> {
    blocking(move || {
        let mut status = status(&app)?;
        // The switch is shown even before a destination is chosen.
        status.auto = auto_on(&*locked(&app.state::<AppState>())?);
        Ok(status)
    })
    .await
}

/// Can the destination be used right now? Not an unplugged drive or an
/// account that isn't connected: those are waited for quietly.
fn usable(app: &AppHandle, destination: &Destination) -> bool {
    super::open_store(app, destination).is_ok()
}

/// What changed since the last look, to start the quiet time again.
type Waiting = Option<(Vec<Found>, Instant)>;

/// One look: tell the window about changes, and back up if it's time.
fn tick(app: &AppHandle, first: bool, waiting: &mut Waiting, last: &mut Vec<Found>) {
    let now = match now(app, true) {
        Ok(Some(now)) => now,
        Ok(None) => return,
        Err(e) => {
            log::debug!("cloud: couldn't look for changes: {}", e.0);
            return;
        }
    };
    let uploads_moved = check_uploaded(&now);
    if first || uploads_moved || *last != now.found {
        last.clone_from(&now.found);
        let _ = app.emit("cloud-status-changed", ());
    }

    if !now.auto || !why_gave_up().is_empty() || !usable(app, &now.destination) {
        *waiting = None;
        return;
    }
    let saved = state::load(now.db)
        .filter(|s| s.destination == now.destination)
        .unwrap_or_else(|| state::State::new(&now.destination));
    let pending = saved.pending(&now.found, first);
    // Nothing to do if all that changed belongs to an app that is open.
    if !pending.iter().any(|f| open_app(f.kind).is_none()) {
        *waiting = None;
        return;
    }
    let quiet = match waiting {
        Some((found, since)) if *found == now.found => since.elapsed() >= QUIET,
        _ => {
            *waiting = Some((now.found.clone(), Instant::now()));
            false
        }
    };
    if !(first || quiet) {
        return;
    }
    *waiting = None;
    back_up(app);
}

fn back_up(app: &AppHandle) {
    // A manual task is running: look again later.
    let Ok(_one) = BUSY.try_lock() else {
        return;
    };
    STOP.store(false, Ordering::Relaxed);
    PREEMPTED.store(false, Ordering::Relaxed);
    RUNNING.store(true, Ordering::Relaxed);
    let say = |text: Option<&str>| {
        let _ = app.emit("cloud-auto", text);
    };
    say(Some("Backing up to the cloud"));
    let _ = app.emit("cloud-status-changed", ());
    let result = run_backup(app, true, &STOP, &|text| say(Some(text)));
    RUNNING.store(false, Ordering::Relaxed);
    say(None);
    match result {
        // Stopped partway: not again until the next start.
        Ok(_) if STOP.load(Ordering::Relaxed) && !PREEMPTED.load(Ordering::Relaxed) => {
            gave_up("stopped".to_string());
        }
        Ok(_) => {}
        // A manual task took over; it isn't a failure.
        Err(_) if PREEMPTED.load(Ordering::Relaxed) => {}
        Err(e) => {
            log::warn!("automatic cloud backup didn't finish: {}", e.0);
            gave_up(e.0);
        }
    }
    changed(app);
}

/// Temporary copies a quit in the middle of a backup left behind.
fn clean_up(app: &AppHandle) {
    let Ok(dir) = data_dir(app) else {
        return;
    };
    let old = |m: &std::fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            // Not one another OpenCrate (a development build) is using.
            .is_some_and(|age| age > Duration::from_secs(24 * 60 * 60))
    };
    let entries = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten();
    // Folders only: the files there (remembered checksums) are kept. The
    // second kind holds the secrets of a sign-in that was being tried out.
    let trials = entries(dir.clone()).filter(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with(".opencrate-signin-")
    });
    for entry in entries(dir.join("cloud-temp")).chain(trials) {
        if entry.metadata().is_ok_and(|m| m.is_dir() && old(&m)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Called during setup: look for changes, starting once the window is up.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_LOOK);
        clean_up(&app);
        let (mut first, mut waiting, mut last) = (true, None, Vec::new());
        loop {
            tick(&app, first, &mut waiting, &mut last);
            first = false;
            std::thread::sleep(TICK);
        }
    });
}
