//! Remote library feature: lets Denon / Engine OS players on the network
//! browse and play OpenCrate's own library, like Engine DJ's "Engine Remote
//! Library" (the network side is the `krate-remote` crate; this file gives
//! it OpenCrate's library and the person's say). Off until turned on in
//! Settings; never serves while Engine DJ runs (it holds the same ports).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use krate_core::audio::artwork;
use krate_core::convert::{engine_dj, keys};
use krate_core::library::RemoteTrack;
use krate_remote::proto;
use krate_remote::{Backend, Player, Query};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{broadcast, oneshot};

use crate::state::*;

const ENABLED: &str = "remote_enabled";

/// The running server and why there is none.
static RUNNING: Mutex<Option<krate_remote::Running>> = Mutex::new(None);
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);
/// The backend of the running server (the answers to the trust popup go here).
static BACKEND: Mutex<Option<Arc<OcBackend>>> = Mutex::new(None);

/// The version string Engine DJ 5.1.0 announces in discovery.
const ENGINE_VERSION: &str = "5.1.0.2acfe893c4";

/// Covers go out at this size (Engine DJ sends 256 px, about 70 KB each; a
/// browse of a few hundred tracks then moves tens of MB over the Wi-Fi, which
/// made an AirPlay stream on the same network stop). The lists show them
/// small.
const COVER_PX: u32 = 128;

/// How long a player waits for the person to answer.
const ASK_FOR: Duration = Duration::from_secs(90);

struct OcBackend {
    app: AppHandle,
    instance: [u8; 16],
    library_id: String,
    events: broadcast::Sender<proto::EventsMessage>,
    /// Where the covers cut for players are kept.
    cover_cache: PathBuf,
    questions: Mutex<HashMap<u64, oneshot::Sender<bool>>>,
    next: AtomicU64,
}

/// A trust question for the window (`remote-trust-request` event).
#[derive(Clone, Serialize)]
struct TrustQuestion {
    id: u64,
    name: String,
    address: String,
}

fn track_id(library_id: &str, id: i64) -> String {
    format!("{id} {library_id}")
}

/// The number in `"<id> <library id>"`.
fn number_of(id: &str) -> Option<i64> {
    id.split(' ').next()?.parse().ok()
}

fn unix_date(date: Option<&str>) -> Option<i64> {
    let d = date?;
    let mut parts = d.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (parts.next()??, parts.next()??, parts.next()??);
    // Days since 1970-01-01 (civil date algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400)
}

impl OcBackend {
    /// Run a library query off the async threads.
    async fn with_library<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut krate_core::library::Library) -> krate_core::Result<T> + Send + 'static,
    ) -> Option<T> {
        let app = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.state::<AppState>();
            let mut lib = locked(&state).ok()?;
            f(&mut lib).ok()
        })
        .await
        .ok()
        .flatten()
    }

    fn info(&self, t: &RemoteTrack) -> proto::Track {
        proto::Track {
            id: track_id(&self.library_id, t.id),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            bpm: t.bpm.unwrap_or(0.0),
            key: t
                .musical_key
                .as_deref()
                .and_then(keys::camelot)
                .unwrap_or_default(),
            rating: i32::from(t.rating.unwrap_or(0)) * 20,
            year: t.year.unwrap_or(0),
            genre: t.genre.clone(),
            comment: t.comment.clone(),
            label: t.label.clone(),
            seconds: t
                .duration_ms
                .map(|d| (d / 1000.0).round() as i32)
                .unwrap_or(0),
            added: unix_date(t.date_added.as_deref()).map(|seconds| proto::Timestamp { seconds }),
        }
    }
}

fn playlist(list: &krate_core::library::RemoteList) -> proto::Playlist {
    proto::Playlist {
        id: list.id.to_string(),
        name: list.name.clone(),
        children: list.children.iter().map(playlist).collect(),
        saved: 1,
    }
}

fn color(c: (u8, u8, u8)) -> proto::Color {
    proto::Color {
        red: i32::from(c.0),
        green: i32::from(c.1),
        blue: i32::from(c.2),
        alpha: 255,
    }
}

impl Backend for OcBackend {
    fn computer_name(&self) -> String {
        krate_core::util::computer_name()
    }

    fn instance_id(&self) -> [u8; 16] {
        self.instance
    }

    fn version(&self) -> String {
        // Players read this as the desktop software's version. With an
        // unknown text ("OpenCrate 0.1.22") the SC6000 browsed fine but
        // refused to download any track (no file request at all, "Track
        // Download Failed ... check Engine DJ desktop software", capture of
        // 2026-10-29), so the version Engine DJ announces is sent: the
        // protocol this speaks is the one of Engine DJ 5.1.0.
        ENGINE_VERSION.to_string()
    }

    async fn trust(&self, player: &Player) -> bool {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut q) = self.questions.lock() {
            q.insert(id, tx);
        }
        let _ = self.app.emit(
            "remote-trust-request",
            TrustQuestion {
                id,
                name: player.name.clone(),
                address: player.address.to_string(),
            },
        );
        let answer = tokio::time::timeout(ASK_FOR, rx).await;
        if let Ok(mut q) = self.questions.lock() {
            q.remove(&id);
        }
        let allowed = matches!(answer, Ok(Ok(true)));
        log::info!(
            "remote library: {} ({}) {}",
            player.name,
            player.address,
            if allowed {
                "was allowed"
            } else {
                "wasn't allowed"
            }
        );
        allowed
    }

    async fn playlists(&self) -> Vec<proto::Playlist> {
        self.with_library(|lib| lib.remote_lists())
            .await
            .map(|lists| lists.iter().map(playlist).collect())
            .unwrap_or_default()
    }

    async fn track_ids(&self, query: &Query, _sort: Option<&proto::Sort>) -> Vec<String> {
        let query = query.clone();
        let ids = self
            .with_library(move |lib| match query {
                Query::All => lib.remote_all_ids(),
                Query::Playlist(id) => lib.remote_list_ids(id.parse().unwrap_or(-1)),
                Query::Search(text) => lib.remote_search_ids(&text),
            })
            .await
            .unwrap_or_default();
        // The players get small numbers (see migration 16).
        let numbers = self
            .with_library(move |lib| lib.remote_numbers(&ids))
            .await
            .unwrap_or_default();
        numbers
            .into_iter()
            .map(|n| track_id(&self.library_id, n))
            .collect()
    }

    async fn tracks(&self, ids: Vec<String>) -> Vec<proto::TrackWithArtwork> {
        let numbers: Vec<i64> = ids.iter().filter_map(|id| number_of(id)).collect();
        let rows = self
            .with_library(move |lib| {
                // Rows come back with the numbers players know them by.
                let mut out = Vec::new();
                for number in numbers {
                    if let Some(id) = lib.remote_track_of(number)? {
                        for mut row in lib.remote_tracks(&[id])? {
                            row.id = number;
                            out.push(row);
                        }
                    }
                }
                Ok(out)
            })
            .await
            .unwrap_or_default();
        // Covers: cut from the files once, then read from the cache folder,
        // several at a time (decoding a cover takes a moment).
        let cache = self.cover_cache.clone();
        let paths: Vec<String> = rows.iter().map(|t| t.location.clone()).collect();
        let covers = tauri::async_runtime::spawn_blocking(move || {
            let mut out: Vec<Option<Vec<u8>>> = vec![None; paths.len()];
            std::thread::scope(|scope| {
                let workers = std::thread::available_parallelism()
                    .map_or(4, |n| n.get())
                    .clamp(2, 8);
                let per = paths.len().div_ceil(workers).max(1);
                for (slots, names) in out.chunks_mut(per).zip(paths.chunks(per)) {
                    let cache = &cache;
                    scope.spawn(move || {
                        for (slot, path) in slots.iter_mut().zip(names) {
                            *slot = artwork::engine_cover_cached(
                                std::path::Path::new(path),
                                cache,
                                COVER_PX,
                            );
                        }
                    });
                }
            });
            out
        })
        .await
        .unwrap_or_default();
        rows.iter()
            .zip(covers.into_iter().chain(std::iter::repeat(None)))
            .map(|(t, png)| proto::TrackWithArtwork {
                track: Some(self.info(t)),
                artwork: png.unwrap_or_default(),
            })
            .collect()
    }

    async fn filters(&self, text: &str) -> proto::Filters {
        let text = text.to_string();
        let Some([genres, artists, albums, bpms, keys]) = self
            .with_library(move |lib| lib.remote_filters(&text))
            .await
        else {
            return proto::Filters::default();
        };
        let entries = |v: Vec<String>| {
            v.into_iter()
                .map(|name| proto::FilterEntry { name })
                .collect::<Vec<_>>()
        };
        let mut genres = entries(genres);
        // Engine DJ starts the genre list with an empty entry ("all").
        genres.insert(0, proto::FilterEntry::default());
        proto::Filters {
            genres,
            artists: entries(artists),
            albums: entries(albums),
            bpms: entries(bpms),
            keys: entries(keys),
        }
    }

    async fn track(&self, id: &str) -> Option<proto::TrackResponse> {
        let number = number_of(id)?;
        let (row, model) = self
            .with_library(move |lib| {
                let Some(id) = lib.remote_track_of(number)? else {
                    return Ok((None, None));
                };
                let row = lib.remote_tracks(&[id])?.into_iter().next().map(|mut r| {
                    r.id = number;
                    r
                });
                let model = lib.remote_track_model(id)?;
                Ok((row, model))
            })
            .await?;
        let (row, model) = (row?, model?);
        log::info!("remote library: a player asked for {id}: {}", row.location);
        let info = self.info(&row);
        let size = row
            .file_size_bytes
            .or_else(|| std::fs::metadata(&row.location).ok().map(|m| m.len()))
            .unwrap_or(0) as i64;
        // The blobs and the overviews (made from the audio if analysis hasn't).
        let performance = tauri::async_runtime::spawn_blocking(move || {
            let perf = engine_dj::player_performance(&model)?;
            let (overview, rgb) = engine_dj::player_overview(&model).unwrap_or_default();
            Some((perf, overview, rgb, model.bpm.unwrap_or(0.0)))
        })
        .await
        .ok()
        .flatten();
        let performance =
            performance.map(|(perf, overview, rgb_overview, bpm)| proto::Performance {
                beat_data: perf.beat_data,
                hot_cues: perf
                    .hot_cues
                    .into_iter()
                    .map(|(slot, name, position, c)| proto::HotCueSlot {
                        slot: i32::from(slot),
                        cue: Some(proto::HotCue {
                            name,
                            position,
                            color: Some(color(c)),
                        }),
                    })
                    .collect(),
                loops: perf
                    .loops
                    .into_iter()
                    .map(|(slot, name, start, end, c)| proto::LoopSlot {
                        slot: i32::from(slot),
                        saved_loop: Some(proto::SavedLoop {
                            name,
                            start,
                            end,
                            color: Some(color(c)),
                        }),
                    })
                    .collect(),
                main_cue: Some(proto::MainCue::default()),
                overview,
                bpm,
                rgb_overview,
            });
        let mine = proto::TrackResponse {
            files: Some(proto::Files {
                files: vec![proto::FileRef {
                    path: format!("<{}>", row.location),
                    size,
                }],
            }),
            performance,
            track: Some(info),
        };
        Some(experiment(mine))
    }

    async fn file(&self, path: &str) -> Option<PathBuf> {
        let wanted = path.to_string();
        self.with_library(move |lib| lib.remote_has_file(&wanted))
            .await?
            .then(|| PathBuf::from(path))
    }

    async fn put_events(&self, player: &str, events: proto::PlayerEvents) {
        // Prototype: the player's cue edits are noted, not stored yet.
        let cues = events
            .performance
            .and_then(|p| p.entry)
            .map(|e| (e.id, e.hot_cues.len(), e.loops.len()));
        if let Some((id, hot, loops)) = cues {
            log::info!(
                "remote library: {player} changed {id}: {hot} hot cues, {loops} loops (not stored yet)"
            );
        }
    }

    fn subscribe(&self) -> broadcast::Receiver<proto::EventsMessage> {
        self.events.subscribe()
    }
}

/// Debug builds only (a way to find which part of our `GetTrack` answer a
/// player doesn't accept): with `KRATE_REMOTE_REPLAY=<file with Engine DJ's
/// captured answer>` and `KRATE_REMOTE_MODE` = `replay` (answer with Engine
/// DJ's bytes), `blobs` (ours, with Engine DJ's beat data and overviews) or
/// `entry` (ours, with Engine DJ's track entry).
#[cfg(debug_assertions)]
fn experiment(mine: proto::TrackResponse) -> proto::TrackResponse {
    use prost::Message;
    let (Ok(file), Ok(mode)) = (
        std::env::var("KRATE_REMOTE_REPLAY"),
        std::env::var("KRATE_REMOTE_MODE"),
    ) else {
        return mine;
    };
    let Some(engine) = std::fs::read(&file)
        .ok()
        .and_then(|b| proto::TrackResponse::decode(b.as_slice()).ok())
    else {
        log::warn!("remote library: experiment: can't read {file}");
        return mine;
    };
    log::warn!("remote library: EXPERIMENT mode {mode}");
    match mode.as_str() {
        "replay" => engine,
        "blobs" => {
            let mut out = mine;
            if let (Some(p), Some(e)) = (out.performance.as_mut(), engine.performance) {
                p.beat_data = e.beat_data;
                p.overview = e.overview;
                p.rgb_overview = e.rgb_overview;
            }
            out
        }
        "entry" => {
            let mut out = mine;
            if let (Some(t), Some(mut e)) = (out.track.as_mut(), engine.track) {
                e.id = t.id.clone();
                *t = e;
            }
            out
        }
        _ => mine,
    }
}

#[cfg(not(debug_assertions))]
fn experiment(mine: proto::TrackResponse) -> proto::TrackResponse {
    mine
}

fn enabled(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .library
        .lock()
        .ok()
        .and_then(|l| l.setting(ENABLED).ok().flatten())
        .as_deref()
        == Some("1")
}

/// Start or stop the server so it matches what's wanted: on in Settings and
/// Engine DJ not running.
fn follow(app: &AppHandle) {
    let want = enabled(app) && !engine_dj::is_engine_running();
    let running = RUNNING.lock().map(|r| r.is_some()).unwrap_or(false);
    if want && !running {
        let ids = app
            .state::<AppState>()
            .library
            .lock()
            .ok()
            .and_then(|mut l| l.remote_ids().ok());
        let Some((instance, library_id)) = ids else {
            return;
        };
        let backend = Arc::new(OcBackend {
            app: app.clone(),
            instance,
            library_id,
            events: broadcast::channel(64).0,
            cover_cache: app
                .path()
                .app_cache_dir()
                .map(|d| d.join("remote-covers"))
                .unwrap_or_else(|_| std::env::temp_dir().join("opencrate-remote-covers")),
            questions: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        });
        let started = tauri::async_runtime::block_on(krate_remote::start(
            backend.clone(),
            Default::default(),
        ));
        match started {
            Ok(r) => {
                log::info!("remote library: started");
                if let Ok(mut slot) = RUNNING.lock() {
                    *slot = Some(r);
                }
                if let Ok(mut slot) = BACKEND.lock() {
                    *slot = Some(backend);
                }
                set_problem(app, None);
            }
            Err(e) => set_problem(
                app,
                Some(format!(
                    "Couldn't start: {e}. Is Engine DJ or another program using the same network ports?"
                )),
            ),
        }
    } else if !want && running {
        if let Ok(mut slot) = RUNNING.lock() {
            *slot = None; // dropping it stops the server
        }
        if let Ok(mut slot) = BACKEND.lock() {
            *slot = None;
        }
        log::info!("remote library: stopped");
        let _ = app.emit("remote-changed", ());
    }
    if !want && enabled(app) && engine_dj::is_engine_running() {
        set_problem(app, Some("Engine DJ is open: it uses the same network ports, so OpenCrate waits until it is closed.".into()));
    } else if !want || running {
        // nothing to add
    }
}

fn set_problem(app: &AppHandle, problem: Option<String>) {
    if let Ok(mut slot) = PROBLEM.lock()
        && *slot != problem
    {
        *slot = problem;
        let _ = app.emit("remote-changed", ());
    }
}

/// Watch the setting and Engine DJ: every few seconds make the server match.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(3));
            follow(&app);
        }
    });
}

/// What Settings → Remote library shows.
#[derive(Debug, Serialize)]
pub struct RemoteStatus {
    pub enabled: bool,
    pub running: bool,
    /// Why it isn't serving though turned on.
    pub problem: Option<String>,
}

#[tauri::command]
pub fn remote_status(app: AppHandle) -> RemoteStatus {
    RemoteStatus {
        enabled: enabled(&app),
        running: RUNNING.lock().map(|r| r.is_some()).unwrap_or(false),
        problem: PROBLEM.lock().ok().and_then(|p| p.clone()),
    }
}

#[tauri::command]
pub async fn remote_set_enabled(app: AppHandle, on: bool) -> CmdResult<RemoteStatus> {
    let handle = app.clone();
    blocking(move || {
        locked(&handle.state::<AppState>())?.set_setting(ENABLED, if on { "1" } else { "0" })?;
        if !on {
            set_problem(&handle, None);
        }
        follow(&handle);
        Ok(remote_status(handle))
    })
    .await
}

/// The person's answer to a player's request (`remote-trust-request`).
#[tauri::command]
pub fn remote_answer(id: u64, allow: bool) {
    if let Ok(slot) = BACKEND.lock()
        && let Some(backend) = slot.as_ref()
        && let Ok(mut questions) = backend.questions.lock()
        && let Some(tx) = questions.remove(&id)
    {
        let _ = tx.send(allow);
    }
}
