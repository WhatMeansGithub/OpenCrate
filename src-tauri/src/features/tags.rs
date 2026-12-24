//! Online tag lookup (Tidy → Tags): fill in album, year, label and genre
//! from iTunes / Discogs / MusicBrainz. This only *finds and plans*; the
//! frontend turns the planned changes into Tidy `TrackFix`es and applies
//! them with the existing `cleanup_apply` (previewed, backed up, undoable).
//! Title and artist are the search key and are never changed.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use krate_core::cleanup::{Field, FieldChange};
use krate_core::lookup;
use krate_core::lookup::cache::{Asked, TagCache};
use krate_core::lookup::tags::{
    CurrentTags, TagInput, TagMode, TagSuggestion, merge, plan_changes,
};
use krate_core::model::ParsedLibrary;
use krate_core::parsers::SourceSpec;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::features::settings::get_settings;
use crate::lookup_net::{LookupClient, Sources, TagWants};
use crate::state::*;

use super::tidy::load_for_tidy;

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac"];

/// How many tracks are looked up at the same time (the services' own rate
/// limiters apply to all of them together).
const LOOKUPS_AT_ONCE: usize = 4;

/// The one client, so the services' rate limits hold across calls.
fn client() -> CmdResult<&'static LookupClient> {
    static CLIENT: OnceLock<LookupClient> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let made = LookupClient::new().map_err(CommandError)?;
    Ok(CLIENT.get_or_init(|| made))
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

/// The library to work on: `Some` = Rekordbox / Engine DJ as Tidy sees it,
/// `None` = OpenCrate's own library.
fn tracks_of(app: &AppHandle, source: &Option<SourceSpec>) -> CmdResult<Arc<ParsedLibrary>> {
    match source {
        Some(s) => Ok(load_for_tidy(app, s)?.0),
        None => {
            // Hold the library lock only for this call.
            let own = locked(&app.state::<AppState>())?.own_parsed()?;
            Ok(Arc::new(own))
        }
    }
}

fn wants_of(fields: &[Field]) -> TagWants {
    TagWants {
        album: fields.contains(&Field::Album),
        year: fields.contains(&Field::Year),
        label: fields.contains(&Field::Label),
        genre: fields.contains(&Field::Genre),
    }
}

#[derive(Serialize)]
pub struct TagGap {
    pub location: String,
    pub display: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: Option<i32>,
    pub genre: String,
    pub label: String,
}

/// Local audio tracks that can be looked up (a usable artist/title). With
/// `only_missing`, only those where at least one of `fields` is empty.
/// Reads the library; changes nothing.
#[tauri::command]
pub async fn tags_scan(
    app: AppHandle,
    source: Option<SourceSpec>,
    fields: Vec<Field>,
    only_missing: bool,
) -> CmdResult<Vec<TagGap>> {
    if matches!(
        source,
        Some(SourceSpec::RekordboxXml { .. } | SourceSpec::TraktorNml { .. })
    ) {
        return Err(CommandError(
            "Tag lookup doesn't change Rekordbox XML or Traktor libraries".into(),
        ));
    }
    blocking(move || {
        let library = tracks_of(&app, &source)?;
        let started = std::time::Instant::now();
        let mut total = 0usize;
        let mut out = Vec::new();
        for t in one_per_file(library.tracks.iter().map(|(_, t)| t)) {
            total += 1;
            let empty = |f: Field| match f {
                Field::Album => t.album.trim().is_empty(),
                Field::Genre => t.genre.trim().is_empty(),
                Field::Label => t.label.trim().is_empty(),
                Field::Year => t.year.is_none_or(|y| y <= 0),
                _ => false,
            };
            if only_missing && !fields.iter().any(|f| empty(*f)) {
                continue;
            }
            if !lookup::build(&t.artist, &t.title, &t.album).is_usable() || !changeable(&t.location)
            {
                continue;
            }
            out.push(TagGap {
                location: t.location.clone(),
                display: display(&t.artist, &t.title),
                artist: t.artist.clone(),
                title: t.title.clone(),
                album: t.album.clone(),
                year: t.year,
                genre: t.genre.clone(),
                label: t.label.clone(),
            });
        }
        log::info!(
            "tag scan: {total} tracks checked, {} listed, {} ms",
            out.len(),
            started.elapsed().as_millis()
        );
        Ok(out)
    })
    .await
}

#[derive(Deserialize)]
pub struct TagWanted {
    pub location: String,
    pub display: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: Option<i32>,
    pub genre: String,
    pub label: String,
}

#[derive(Serialize, Clone)]
pub struct TagMatch {
    pub location: String,
    pub display: String,
    /// What the services agreed on; `None` when nothing matched.
    pub suggestion: Option<TagSuggestion>,
    /// The fields to change (empty when everything is filled already).
    pub changes: Vec<FieldChange>,
    /// The best match was only "probably the same song": show the changes
    /// but leave them unticked.
    pub needs_review: bool,
    /// Why the search failed (network), if it did.
    pub error: Option<String>,
}

/// Set by `tags_find_stop`; `tags_find` looks at it between tracks.
static TAGS_STOP: AtomicBool = AtomicBool::new(false);

/// Ask a running `tags_find` to stop after the current track.
#[tauri::command]
pub fn tags_find_stop() {
    TAGS_STOP.store(true, Ordering::SeqCst);
}

/// Earlier answers, shared by the workers (`None`: the cache couldn't be
/// opened, so everything is asked).
struct Kept {
    cache: Option<std::sync::Mutex<TagCache>>,
    /// The services switched on, as the cache remembers them.
    sources: String,
    /// Ask again even where there is an answer.
    fresh: bool,
    reused: AtomicUsize,
}

impl Kept {
    fn get(&self, q: &lookup::Query, wants: u8) -> Option<Vec<TagInput>> {
        if self.fresh {
            return None;
        }
        let cache = self.cache.as_ref()?.lock().ok()?;
        let asked = Asked {
            sources: &self.sources,
            wants,
        };
        let found = cache.get(q, asked).ok().flatten()?;
        self.reused.fetch_add(1, Ordering::SeqCst);
        Some(found)
    }

    fn put(&self, q: &lookup::Query, wants: u8, results: &[TagInput]) {
        let Some(Ok(cache)) = self.cache.as_ref().map(|c| c.lock()) else {
            return;
        };
        let asked = Asked {
            sources: &self.sources,
            wants,
        };
        if let Err(e) = cache.put(q, asked, results) {
            log::warn!("couldn't keep a tag lookup: {e}");
        }
    }
}

fn bits_of(w: TagWants) -> u8 {
    u8::from(w.album) | u8::from(w.year) << 1 | u8::from(w.label) << 2 | u8::from(w.genre) << 3
}

/// Look up one track and plan its changes.
async fn lookup_one(
    w: TagWanted,
    client: &'static LookupClient,
    kept: &Kept,
    sources: &Sources,
    fields: &[Field],
    mode: TagMode,
) -> TagMatch {
    let query = lookup::build(&w.artist, &w.title, &w.album);
    let mut m = TagMatch {
        location: w.location.clone(),
        display: w.display.clone(),
        suggestion: None,
        changes: Vec::new(),
        needs_review: false,
        error: None,
    };
    let wants = wants_of(fields);
    let inputs = match kept.get(&query, bits_of(wants)) {
        Some(inputs) => inputs,
        None => match client.find_tags(&query, sources, wants).await {
            Ok((results, complete)) => {
                let inputs: Vec<TagInput> = results
                    .into_iter()
                    .map(|r| TagInput {
                        source: r.source.to_string(),
                        confidence: r.confidence,
                        album: r.album,
                        year: r.year,
                        label: r.label,
                        genre: r.genre,
                    })
                    .collect();
                // With a service unreachable the answer may be thin.
                if complete {
                    kept.put(&query, bits_of(wants), &inputs);
                }
                inputs
            }
            Err(e) => {
                m.error = Some(e);
                return m;
            }
        },
    };
    if let Some(s) = merge(&inputs) {
        let current = CurrentTags {
            album: w.album,
            year: w.year,
            label: w.label,
            genre: w.genre,
        };
        m.changes = plan_changes(&current, &s, fields, mode);
        m.needs_review = !s.exact;
        m.suggestion = Some(s);
    }
    m
}

fn progress(app: &AppHandle, done: usize, total: usize) {
    let _ = app.emit(
        "tags-find-progress",
        serde_json::json!({ "done": done, "total": total }),
    );
}

/// Look up tags for `wanted`, four tracks at a time. Emits
/// `tags-find-progress` {done,total}, `tags-find-result` (a `TagMatch`) as
/// each track finishes (in no particular order) and `tags-find-stats` (what
/// each source did) at the end; also returns every result. Changes nothing in
/// any library. Songs searched before are answered from the lookup cache
/// unless `fresh`.
#[tauri::command]
pub async fn tags_find(
    app: AppHandle,
    wanted: Vec<TagWanted>,
    fields: Vec<Field>,
    mode: TagMode,
    fresh: bool,
) -> CmdResult<Vec<TagMatch>> {
    let client = client()?;
    TAGS_STOP.store(false, Ordering::SeqCst);
    let settings = get_settings(app.state::<AppState>())?;
    let off = |name: &str| settings.art_sources_off.iter().any(|s| s == name);
    let sources = Arc::new(Sources {
        itunes: !off("itunes"),
        deezer: false, // Deezer has no tags we use
        // Discogs only with the user's own token.
        discogs_token: Some(settings.discogs_token.0.trim().to_string())
            .filter(|t| !t.is_empty() && !off("discogs")),
        musicbrainz: !off("musicbrainz"),
    });
    let names = [
        sources.itunes.then_some("itunes"),
        sources.discogs_token.is_some().then_some("discogs"),
        sources.musicbrainz.then_some("musicbrainz"),
    ];
    let cache = TagCache::open(&data_dir(&app)?.join("tag-lookups.db"))
        .inspect_err(|e| log::warn!("tag lookups won't be remembered: {e}"))
        .ok();
    let kept = Arc::new(Kept {
        cache: cache.map(std::sync::Mutex::new),
        sources: names.into_iter().flatten().collect::<Vec<_>>().join(","),
        fresh,
        reused: AtomicUsize::new(0),
    });
    let fields = Arc::new(fields);
    client.take_stats(); // start the numbers from zero
    let started = std::time::Instant::now();
    let total = wanted.len();
    let queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
        wanted,
    )));
    let results = Arc::new(std::sync::Mutex::new(Vec::with_capacity(total)));
    let done = Arc::new(AtomicUsize::new(0));
    let workers: Vec<_> = (0..LOOKUPS_AT_ONCE.min(total.max(1)))
        .map(|_| {
            let (app, queue, results, done) =
                (app.clone(), queue.clone(), results.clone(), done.clone());
            let (sources, fields, kept) = (sources.clone(), fields.clone(), kept.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    if TAGS_STOP.load(Ordering::SeqCst) {
                        break;
                    }
                    let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(w) = next else { break };
                    let found = lookup_one(w, client, &kept, &sources, &fields, mode).await;
                    let _ = app.emit("tags-find-result", &found);
                    if let Ok(mut r) = results.lock() {
                        r.push(found);
                    }
                    let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                    progress(&app, n, total);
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
    let stats = client.take_stats();
    for s in &stats {
        log::info!(
            "tag lookup, {}: asked {}, exact {}, maybe {}, none {}, failed {}, avg {} ms",
            s.source,
            s.asked,
            s.exact,
            s.maybe,
            s.none,
            s.failed,
            s.total_ms / u64::from(s.asked.max(1))
        );
    }
    let with_changes = out.iter().filter(|m| !m.changes.is_empty()).count();
    let review = out
        .iter()
        .filter(|m| m.needs_review && !m.changes.is_empty())
        .count();
    let errors = out.iter().filter(|m| m.error.is_some()).count();
    log::info!(
        "tag lookup: {} of {total} tracks in {:.1} s ({} searched before), {with_changes} with changes ({review} to review), {errors} failed",
        out.len(),
        started.elapsed().as_secs_f64(),
        kept.reused.load(Ordering::SeqCst)
    );
    let _ = app.emit("tags-find-stats", &stats);
    progress(&app, out.len(), total);
    Ok(out)
}
