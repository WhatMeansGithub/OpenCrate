//! Artwork feature (Tidy → Artwork): find tracks without a cover and look
//! one up online, shrink oversized covers, undo either. The work is in
//! `krate_core::lookup` / `cleanup::artwork_apply`; the network clients are
//! in `crate::lookup_net`. Rekordbox's own copy of the art is not touched
//! (it picks up a new cover through "Reload Tag").

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use krate_core::audio::artwork;
use krate_core::cleanup::apply::EngineTarget;
use krate_core::cleanup::artwork_apply::{self, ArtworkSet, Job};
use krate_core::convert;
use krate_core::lookup::{self, Confidence, local};
use krate_core::model::ParsedLibrary;
use krate_core::parsers::SourceSpec;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::features::settings::get_settings;
use crate::lookup_net::{LookupClient, Sources};
use crate::state::*;
use crate::tag_apply::{KEEP_GOING, engine_for};

use super::tidy::load_for_tidy;

/// Largest image we download (covers are a few hundred KB; this only
/// guards against a wrong URL).
const MAX_DOWNLOAD: usize = 15 * 1024 * 1024;

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac"];

/// The one client, so MusicBrainz's 1 request/second limit holds across calls.
fn client() -> CmdResult<&'static LookupClient> {
    static CLIENT: OnceLock<LookupClient> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let made = LookupClient::new().map_err(CommandError)?;
    Ok(CLIENT.get_or_init(|| made))
}

fn progress(app: &AppHandle, event: &str, done: usize, total: usize) {
    let _ = app.emit(event, serde_json::json!({ "done": done, "total": total }));
}

/// The library to work on: `Some` = a Rekordbox / Engine DJ library (as Tidy
/// sees it), `None` = OpenCrate's own library (every song once, whichever
/// app it came from).
fn tracks_of(app: &AppHandle, source: &Option<SourceSpec>) -> CmdResult<Arc<ParsedLibrary>> {
    match source {
        Some(s) => Ok(load_for_tidy(app, s)?.0),
        None => {
            // Take the library lock only for this call (never while calling
            // something else that locks).
            let own = locked(&app.state::<AppState>())?.own_parsed()?;
            Ok(Arc::new(own))
        }
    }
}

/// Where Engine DJ's library is, for updating its covers: the one being
/// worked on, else this computer's default.
fn engine_dir_of(source: &Option<SourceSpec>) -> Option<std::path::PathBuf> {
    match source {
        Some(s) => engine_for(s),
        None => engine_for(&SourceSpec::EngineDj { path: None }),
    }
}

/// Run `work` over `items` on all CPU cores (in order of the results, not of
/// completion) and keep what it returns. `progress(done)` is called as items
/// finish, from worker threads. Reading tags and decoding covers is
/// independent per file, so this is a plain speed-up.
fn parallel_filter_map<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Option<R> + Sync,
    progress: impl Fn(usize) + Sync,
) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 8);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<(usize, R)>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    // Each worker takes the next unclaimed item.
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(item) = items.get(i) else { break };
                    if let Some(r) = work(item)
                        && let Ok(mut out) = results.lock()
                    {
                        out.push((i, r));
                    }
                    progress(done.fetch_add(1, Ordering::SeqCst) + 1);
                }
            });
        }
    });
    let mut out = results.into_inner().unwrap_or_default();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// A local audio file we may change (never one on a USB stick).
fn changeable(location: &str) -> bool {
    !location.starts_with("/Volumes/")
        && Path::new(location)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        && Path::new(location).is_file()
}

fn display(artist: &str, title: &str) -> String {
    match (artist.is_empty(), title.is_empty()) {
        (false, false) => format!("{artist} - {title}"),
        (true, false) => title.to_string(),
        _ => artist.to_string(),
    }
}

#[derive(Serialize)]
pub struct ArtGap {
    pub location: String,
    /// ISO date the track was added to the library, if the app says.
    pub date_added: Option<String>,
    pub display: String,
    pub artist: String,
    pub title: String,
    pub album: String,
}

/// Tracks of `source` whose file has no embedded cover (and enough tags to
/// search with). Reads each file's tags; changes nothing. Emits
/// `art-scan-progress`.
#[tauri::command]
pub async fn art_scan(app: AppHandle, source: Option<SourceSpec>) -> CmdResult<Vec<ArtGap>> {
    if matches!(source, Some(SourceSpec::RekordboxXml { .. })) {
        return Err(CommandError(
            "Artwork lookup doesn't change Rekordbox XML libraries".into(),
        ));
    }
    blocking(move || {
        let library = tracks_of(&app, &source)?;
        let tracks: Vec<_> = library.tracks.iter().map(|(_, t)| t).collect();
        let total = tracks.len();
        let started = std::time::Instant::now();
        let out = parallel_filter_map(
            &tracks,
            |t| {
                if !changeable(&t.location)
                    || artwork::embedded(Path::new(&t.location)).is_some()
                    || !lookup::build(&t.artist, &t.title, &t.album).is_usable()
                {
                    return None;
                }
                Some(ArtGap {
                    location: t.location.clone(),
                    date_added: t.date_added.clone(),
                    display: display(&t.artist, &t.title),
                    artist: t.artist.clone(),
                    title: t.title.clone(),
                    album: t.album.clone(),
                })
            },
            |done| {
                if done % 25 == 0 {
                    progress(&app, "art-scan-progress", done, total);
                }
            },
        );
        progress(&app, "art-scan-progress", total, total);
        log::info!(
            "artwork scan: {total} tracks checked, {} without a cover, {} ms",
            out.len(),
            started.elapsed().as_millis()
        );
        Ok(out)
    })
    .await
}

#[derive(Deserialize)]
pub struct ArtWanted {
    pub location: String,
    pub artist: String,
    pub title: String,
    pub album: String,
}

#[derive(Serialize)]
pub struct ArtOption {
    pub source: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    /// A web address, or (for covers found on this computer) the path of a
    /// candidate file OpenCrate saved for `art_apply`.
    pub image_url: String,
    pub confidence: Confidence,
    /// A small inline picture for the screen, for covers that aren't web
    /// addresses (found on this computer).
    pub preview: Option<String>,
    /// Where on this computer a local cover came from ("cover.jpg in the
    /// track's folder"), for the screen.
    pub label: Option<String>,
    /// A small picture (Engine DJ keeps 256 px covers).
    pub low_resolution: bool,
}

/// Folder for covers found on this computer while a lookup runs: the
/// screen shows them, and `art_apply` reads the chosen one from here.
fn candidates_dir(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    Ok(data_dir(app)?.join("art-candidates"))
}

/// Save a local cover's bytes as a candidate file (named by its content,
/// so identical covers share a file); returns its path.
fn save_candidate(dir: &Path, image: &[u8]) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    image.hash(&mut h);
    let path = dir.join(format!("{:016x}-{}.img", h.finish(), image.len()));
    if !path.exists() {
        std::fs::create_dir_all(dir).ok()?;
        std::fs::write(&path, image).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

#[derive(Serialize)]
pub struct ArtMatch {
    pub location: String,
    /// Best first; empty when nothing matched.
    pub options: Vec<ArtOption>,
    /// Why the search failed (network), if it did.
    pub error: Option<String>,
}

type LocalIndexes = Arc<(
    Option<local::RekordboxArtIndex>,
    Option<local::EngineArtIndex>,
)>;

/// Read Rekordbox's and Engine DJ's cover lists once (either may be missing:
/// the app isn't installed, or its library can't be read).
fn load_local_indexes() -> CmdResult<LocalIndexes> {
    let rekordbox = krate_core::parsers::rekordbox_db::detect().and_then(|l| {
        let share = l.db_path.parent()?.join("share");
        local::RekordboxArtIndex::load(&l.db_path, &share).ok()
    });
    let engine = krate_core::parsers::engine_dj::detect()
        .and_then(|dir| local::EngineArtIndex::load(&dir).ok());
    Ok(Arc::new((rekordbox, engine)))
}

/// Set by `art_find_stop`; `art_find` looks at it between tracks.
static FIND_STOP: AtomicBool = AtomicBool::new(false);

/// Ask a running `art_find` to stop after the current track. What it has
/// found so far was already sent.
#[tauri::command]
pub fn art_find_stop() {
    FIND_STOP.store(true, Ordering::SeqCst);
}

/// How many tracks are looked up at the same time. Each online service has
/// its own limiter (MusicBrainz and Discogs one request a second, shared by
/// all of these), so more tracks in flight only keeps them all busy.
const LOOKUPS_AT_ONCE: usize = 4;

/// Look up covers for one track: first this computer, then (unless an
/// exact full-size match was found there) the online sources.
async fn lookup_one(
    w: ArtWanted,
    client: &'static LookupClient,
    sources: &Sources,
    local: &Option<LocalIndexes>,
    cand_dir: &Path,
) -> ArtMatch {
    let query = lookup::build(&w.artist, &w.title, &w.album);
    let mut options: Vec<ArtOption> = Vec::new();
    if let Some(indexes) = local {
        let (indexes, location, album) = (indexes.clone(), w.location.clone(), w.album.clone());
        let found = blocking(move || {
            Ok(local::find_local(
                Path::new(&location),
                &album,
                indexes.0.as_ref(),
                indexes.1.as_ref(),
            ))
        })
        .await
        .unwrap_or_default();
        for l in found {
            let Some(path) = save_candidate(cand_dir, &l.image) else {
                continue;
            };
            options.push(ArtOption {
                source: l.source.to_string(),
                artist: w.artist.clone(),
                title: w.title.clone(),
                album: w.album.clone(),
                image_url: path,
                confidence: l.confidence,
                preview: artwork_apply::preview_data_url(&l.image, 600),
                label: Some(l.label),
                low_resolution: l.low_resolution,
            });
        }
    }
    // A full-size exact match on this computer needs no network.
    let settled = options
        .iter()
        .any(|o| o.confidence == Confidence::Exact && !o.low_resolution);
    let mut error = None;
    if !settled {
        match client.find_art(&query, sources).await {
            Ok(results) => options.extend(results.into_iter().map(|r| ArtOption {
                source: r.source.to_string(),
                artist: r.candidate.artist,
                title: r.candidate.title,
                album: r.candidate.album,
                image_url: r.image_url,
                confidence: r.confidence,
                preview: None,
                label: None,
                low_resolution: false,
            })),
            // Only an error when nothing on this computer helped either.
            Err(e) if options.is_empty() => error = Some(e),
            Err(_) => {}
        }
    }
    ArtMatch {
        location: w.location,
        options,
        error,
    }
}

/// Look up covers for `wanted`, several tracks at a time (the services'
/// rate limits apply to all of them together). Emits `art-find-progress`
/// {done,total} as tracks finish and `art-find-result` (an `ArtMatch`) as
/// soon as each track is done, so the list can fill while the search runs
/// (in no particular order). Returns every result at the end, and emits
/// `art-find-stats` (what each source did) when the run is over.
#[tauri::command]
pub async fn art_find(app: AppHandle, wanted: Vec<ArtWanted>) -> CmdResult<Vec<ArtMatch>> {
    let client = client()?;
    FIND_STOP.store(false, Ordering::SeqCst);
    let settings = get_settings(app.state::<AppState>())?;
    let off = |name: &str| settings.art_sources_off.iter().any(|s| s == name);
    let sources = Arc::new(Sources {
        itunes: !off("itunes"),
        deezer: !off("deezer"),
        // Discogs only with the user's own token.
        discogs_token: Some(settings.discogs_token.0.trim().to_string())
            .filter(|t| !t.is_empty() && !off("discogs")),
        musicbrainz: !off("musicbrainz"),
    });
    // Covers already on this computer: pictures in the album folder, other
    // tracks of the same album, Rekordbox's and Engine DJ's own copies.
    // Indexes are read once for the whole run.
    let cand_dir = candidates_dir(&app)?;
    let local = if off("local") {
        None
    } else {
        let _ = std::fs::remove_dir_all(&cand_dir);
        Some(blocking(load_local_indexes).await?)
    };
    client.take_stats(); // start the numbers from zero
    let started = std::time::Instant::now();
    let total = wanted.len();
    let queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
        wanted,
    )));
    let results = Arc::new(std::sync::Mutex::new(Vec::with_capacity(total)));
    let done = Arc::new(AtomicUsize::new(0));
    // A small pool of workers, each taking the next track from the queue.
    let workers: Vec<_> = (0..LOOKUPS_AT_ONCE.min(total.max(1)))
        .map(|_| {
            let (app, queue, results, done) =
                (app.clone(), queue.clone(), results.clone(), done.clone());
            let (sources, local, cand_dir) = (sources.clone(), local.clone(), cand_dir.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    if FIND_STOP.load(Ordering::SeqCst) {
                        break;
                    }
                    let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(w) = next else { break };
                    let found = lookup_one(w, client, &sources, &local, &cand_dir).await;
                    let _ = app.emit("art-find-result", &found);
                    if let Ok(mut r) = results.lock() {
                        r.push(found);
                    }
                    let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                    progress(&app, "art-find-progress", n, total);
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.await;
    }
    let out = results
        .lock()
        .map(|mut r| std::mem::take(&mut *r))
        .unwrap_or_default();
    // What each source contributed, to help choose which to use.
    let stats = client.take_stats();
    for s in &stats {
        log::info!(
            "artwork lookup, {}: asked {}, exact {}, maybe {}, none {}, failed {}, avg {} ms",
            s.source,
            s.asked,
            s.exact,
            s.maybe,
            s.none,
            s.failed,
            s.total_ms / u64::from(s.asked.max(1))
        );
    }
    log::info!(
        "artwork lookup: {} of {total} tracks in {:.1} s",
        out.len(),
        started.elapsed().as_secs_f64()
    );
    let _ = app.emit("art-find-stats", &stats);
    progress(&app, "art-find-progress", out.len(), total);
    Ok(out)
}

/// Check a Discogs token (Settings → Tidy → Missing artwork): returns the
/// Discogs user name it belongs to. The token is only sent to Discogs.
#[tauri::command]
pub async fn art_test_discogs_token(token: String) -> CmdResult<String> {
    client()?
        .test_discogs_token(token.trim())
        .await
        .map_err(CommandError)
}

/// The bytes of a candidate file saved by `art_find`. Refuses any path
/// outside the candidates folder.
fn read_candidate(app: &AppHandle, path: &str) -> Result<Vec<u8>, String> {
    let dir = candidates_dir(app)
        .map_err(|e| e.0)?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let file = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(&dir) {
        return Err("not a saved candidate cover".into());
    }
    std::fs::read(&file).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
pub struct ArtPick {
    pub location: String,
    pub display: String,
    pub image_url: String,
}

/// Download the chosen covers and put them into the files (backed up
/// first) and Engine DJ. Emits `apply-progress`.
#[tauri::command]
pub async fn art_apply(
    app: AppHandle,
    source: Option<SourceSpec>,
    picks: Vec<ArtPick>,
    label: String,
) -> CmdResult<ArtworkSet> {
    let client = client()?;
    let mut jobs = Vec::new();
    let mut failed = Vec::new();
    for p in picks {
        if !changeable(&p.location) {
            failed.push(p.display);
            continue;
        }
        let bytes = if p.image_url.starts_with("https://") {
            client.download(&p.image_url, MAX_DOWNLOAD).await
        } else {
            // A cover found on this computer: only files OpenCrate saved as
            // candidates can be read this way (never an arbitrary path).
            read_candidate(&app, &p.image_url)
        };
        let made = match bytes {
            Ok(bytes) => artwork_apply::new_cover_job(&p.location, &p.display, &bytes)
                .map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match made {
            Ok(job) => jobs.push(job),
            Err(e) => {
                log::warn!("artwork for {}: {e}", p.display);
                failed.push(p.display);
            }
        }
    }
    if jobs.is_empty() {
        return Err(CommandError(format!(
            "No artwork could be downloaded{}",
            if failed.is_empty() {
                String::new()
            } else {
                format!(" ({} failed)", failed.len())
            }
        )));
    }
    blocking(move || apply_jobs(&app, &source, jobs, &label)).await
}

#[derive(Serialize)]
pub struct ShrinkItem {
    pub location: String,
    pub display: String,
    pub before: String,
    pub after: String,
    pub before_bytes: usize,
    pub after_bytes: usize,
    /// Shrinking also turns it into a baseline JPEG every player can show.
    pub fixes_compatibility: bool,
    pub reason: artwork_apply::ShrinkReason,
    /// Tick it by default (see `ShrinkPlan::recommended`).
    pub recommended: bool,
}

/// Covers that Health flags (too big, PNG, CMYK, progressive) and what
/// shrinking would make of them. Reads files; changes nothing. Emits
/// `art-scan-progress`.
#[tauri::command]
pub async fn art_shrink_scan(
    app: AppHandle,
    source: Option<SourceSpec>,
) -> CmdResult<Vec<ShrinkItem>> {
    blocking(move || {
        let library = tracks_of(&app, &source)?;
        let tracks: Vec<_> = library.tracks.iter().map(|(_, t)| t).collect();
        let total = tracks.len();
        let started = std::time::Instant::now();
        // Decoding and resizing each flagged cover (to know the exact size
        // afterwards) is the slow part, so the files are done in parallel.
        let out = parallel_filter_map(
            &tracks,
            |t| {
                if !changeable(&t.location) {
                    return None;
                }
                // A cover that can't be decoded is skipped here; Health lists it.
                let (job, plan) =
                    artwork_apply::shrink_plan(&t.location, &display(&t.artist, &t.title))
                        .ok()??;
                Some(ShrinkItem {
                    location: job.location,
                    display: job.display,
                    before: job.before,
                    after: job.after,
                    before_bytes: plan.before_bytes,
                    after_bytes: plan.after_bytes,
                    fixes_compatibility: plan.fixes_compatibility,
                    reason: plan.reason,
                    recommended: plan.recommended,
                })
            },
            |done| {
                if done % 25 == 0 {
                    progress(&app, "art-scan-progress", done, total);
                }
            },
        );
        progress(&app, "art-scan-progress", total, total);
        log::info!(
            "shrink scan: {total} tracks checked, {} covers listed, {} ms",
            out.len(),
            started.elapsed().as_millis()
        );
        Ok(out)
    })
    .await
}

/// Shrink the covers of `locations` (from `art_shrink_scan`).
#[tauri::command]
pub async fn art_shrink_apply(
    app: AppHandle,
    source: Option<SourceSpec>,
    locations: Vec<String>,
) -> CmdResult<ArtworkSet> {
    blocking(move || {
        let jobs: Vec<Job> = locations
            .iter()
            .filter(|l| changeable(l))
            .filter_map(|l| {
                let name = Path::new(l)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                artwork_apply::shrink_job(l, &name).ok().flatten()
            })
            .collect();
        if jobs.is_empty() {
            return Err(CommandError("Nothing to shrink".into()));
        }
        apply_jobs(&app, &source, jobs, "Shrink artwork")
    })
    .await
}

/// Write `jobs` into the files and Engine DJ (if it should follow).
/// Blocking.
fn apply_jobs(
    app: &AppHandle,
    source: &Option<SourceSpec>,
    jobs: Vec<Job>,
    label: &str,
) -> CmdResult<ArtworkSet> {
    let state = app.state::<AppState>();
    let settings = get_settings(app.state::<AppState>())?;
    let root = tag_backups_root(app)?;
    let backups = backups_root(app)?;
    let engine_dir = if settings.write_engine_db {
        engine_dir_of(source)
    } else {
        None
    };
    // Refuse before changing any file if Engine has these tracks but is
    // open: the files and Engine must not end up out of step.
    if let Some(dir) = &engine_dir {
        let locations: Vec<String> = jobs.iter().map(|j| j.location.clone()).collect();
        if convert::engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
            && convert::engine_dj::is_engine_running()
        {
            return Err(CommandError(
                "Engine DJ is open. Close it so OpenCrate can update it too, then apply again."
                    .into(),
            ));
        }
    }
    let stop = state.apply_stop.clone();
    stop.store(KEEP_GOING, std::sync::atomic::Ordering::SeqCst);
    let mut last = std::time::Instant::now();
    let set = artwork_apply::apply(
        &jobs,
        label,
        settings.file_backup_mode,
        &root,
        engine_dir.as_deref().map(|dir| EngineTarget {
            library_dir: dir,
            backups_root: &backups,
        }),
        |done, total| {
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                progress(app, "apply-progress", done, total);
            }
        },
        || stop.load(std::sync::atomic::Ordering::SeqCst) != KEEP_GOING,
    )?;
    // Keep the number of Engine DJ backups in check, as other writes do.
    if let Some(dir) = &engine_dir {
        let target = krate_core::backup::Target::EngineDj {
            library_dir: dir.clone(),
        };
        let _ = krate_core::backup::prune(&target, &backups, BACKUPS_TO_KEEP);
    }
    Ok(set)
}

/// Artwork change sets, newest first.
#[tauri::command]
pub async fn art_history(app: AppHandle) -> CmdResult<Vec<ArtworkSet>> {
    blocking(move || Ok(artwork_apply::list(&tag_backups_root(&app)?)?)).await
}

/// Save an M3U8 playlist of the tracks one artwork change set changed
/// (by its folder), to import into Rekordbox: select them all there and
/// use "Reload Tag" to show the new covers. Returns how many it lists.
#[tauri::command]
pub async fn art_export_playlist(app: AppHandle, dir: String, dest: String) -> CmdResult<usize> {
    blocking(move || {
        let set = artwork_apply::list(&tag_backups_root(&app)?)?
            .into_iter()
            .find(|s| s.dir == Path::new(&dir))
            .ok_or_else(|| CommandError("that change set no longer exists".into()))?;
        let locations: Vec<String> = set
            .entries
            .iter()
            .filter(|e| e.applied())
            .map(|e| e.location.clone())
            .collect();
        krate_core::cleanup::apply::write_m3u8(
            Path::new(&dest),
            "OpenCrate - Reload Tag (artwork)",
            &locations,
        )?;
        Ok(locations.len())
    })
    .await
}

/// Undo one artwork change set (by its folder): files restored byte for
/// byte, Engine DJ pointed at the restored covers.
#[tauri::command]
pub async fn art_undo(
    app: AppHandle,
    source: Option<SourceSpec>,
    dir: String,
) -> CmdResult<artwork_apply::Undone> {
    blocking(move || {
        let root = tag_backups_root(&app)?;
        let set = artwork_apply::list(&root)?
            .into_iter()
            .find(|s| s.dir == Path::new(&dir))
            .ok_or_else(|| CommandError("that change set no longer exists".into()))?;
        let backups = backups_root(&app)?;
        let engine_dir = engine_dir_of(&source);
        if let Some(d) = &engine_dir {
            let files: Vec<String> = set.entries.iter().map(|e| e.location.clone()).collect();
            if convert::engine_dj::count_tracks(d, &files).unwrap_or(0) > 0
                && convert::engine_dj::is_engine_running()
            {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can update it too, then undo again."
                        .into(),
                ));
            }
        }
        Ok(artwork_apply::undo(
            &set,
            engine_dir.as_deref().map(|d| EngineTarget {
                library_dir: d,
                backups_root: &backups,
            }),
        )?)
    })
    .await
}
