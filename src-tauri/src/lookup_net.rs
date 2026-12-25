//! Online cover-art lookup: iTunes Search, Deezer, Discogs (with a user
//! token), then MusicBrainz + Cover Art Archive. No scraping, no accounts. The JSON handling is in small pure
//! functions (tested below); the network code only fetches bytes.

use krate_core::lookup::{Candidate, Confidence, Query, judge, same_album};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

/// One possible cover for a track.
#[derive(Debug, Clone)]
pub struct ArtResult {
    /// "itunes", "deezer", "discogs" or "musicbrainz".
    pub source: &'static str,
    pub candidate: Candidate,
    pub image_url: String,
    pub confidence: Confidence,
}

/// Which cover sources `find_art` may ask.
#[derive(Debug, Clone)]
pub struct Sources {
    pub itunes: bool,
    pub deezer: bool,
    /// The user's Discogs token; `None` switches Discogs off.
    pub discogs_token: Option<String>,
    pub musicbrainz: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            itunes: true,
            deezer: true,
            discogs_token: None,
            musicbrainz: true,
        }
    }
}

/// What one source says about a track's tags (album, year, label, genre).
#[derive(Debug, Clone)]
pub struct TagResult {
    /// "itunes", "discogs" or "musicbrainz".
    pub source: &'static str,
    pub candidate: Candidate,
    pub album: String,
    pub year: Option<i32>,
    pub label: String,
    pub genre: String,
    pub confidence: Confidence,
}

/// Which tag fields the caller wants; `find_tags` stops asking more
/// sources once the best results cover all of them.
#[derive(Debug, Clone, Copy, Default)]
pub struct TagWants {
    pub album: bool,
    pub year: bool,
    pub label: bool,
    pub genre: bool,
}

impl TagWants {
    /// Whether `results` (judged by their best confidence) have a value for
    /// every wanted field.
    fn covered_by(&self, results: &[TagResult]) -> bool {
        let Some(best) = results.iter().map(|r| r.confidence).max() else {
            return false;
        };
        let top = || results.iter().filter(move |r| r.confidence == best);
        (!self.album || top().any(|r| !r.album.is_empty()))
            && (!self.year || top().any(|r| r.year.is_some()))
            && (!self.label || top().any(|r| !r.label.is_empty()))
            && (!self.genre || top().any(|r| !r.genre.is_empty()))
    }
}

const MAX_RESULTS: usize = 8;
/// MusicBrainz allows 1 request per second.
const MB_GAP: Duration = Duration::from_millis(1100);
/// Deezer: stay well under its limit (about 5 requests a second).
const DEEZER_GAP: Duration = Duration::from_millis(200);
/// Apple allows about 20 searches a minute. Faster works for a short burst,
/// then iTunes refuses nearly everything (seen: 713 of 801 searches failed).
const ITUNES_GAP: Duration = Duration::from_millis(3100);
/// Discogs allows 60 requests a minute with a token.
const DISCOGS_GAP: Duration = Duration::from_millis(1100);
/// How long to wait before the single retry after a 429 / 503.
const RETRY_WAIT: Duration = Duration::from_secs(2);
/// How long to leave a service alone after it says 403 ("slow down"): a
/// short wait doesn't end iTunes' block.
const BLOCKED_WAIT: Duration = Duration::from_secs(30);

/// Spaces out requests to one service: `wait()` returns once at least `gap`
/// has passed since the previous caller was let through.
struct Limiter {
    /// When the next request may start. A tokio `Mutex` (not std's) because
    /// we hold it across an `.await` while sleeping.
    next: Mutex<Instant>,
    gap: Duration,
}

impl Limiter {
    fn new(gap: Duration) -> Self {
        Self {
            next: Mutex::new(Instant::now()),
            gap,
        }
    }

    async fn wait(&self) {
        let mut next = self.next.lock().await;
        if *next > Instant::now() {
            tokio::time::sleep_until(*next).await;
        }
        *next = Instant::now() + self.gap;
    }

    /// Let nobody through for this long.
    async fn pause(&self, how_long: Duration) {
        let mut next = self.next.lock().await;
        *next = (*next).max(Instant::now() + how_long);
    }
}

/// Which sources ran and how many of those failed.
#[derive(Default)]
struct Tally {
    ran: u32,
    failed: u32,
    last_error: String,
}

/// What one source did over a lookup run, to help choose which to use.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct SourceStat {
    pub source: String,
    /// Tracks this source was asked about (it only runs when the sources
    /// before it found no exact match).
    pub asked: u32,
    pub exact: u32,
    pub maybe: u32,
    pub none: u32,
    pub failed: u32,
    /// Total time spent waiting on it, in milliseconds.
    pub total_ms: u64,
}

pub struct LookupClient {
    stats: std::sync::Mutex<Vec<SourceStat>>,
    http: reqwest::Client,
    mb: Limiter,
    itunes: Limiter,
    deezer: Limiter,
    discogs: Limiter,
}

impl LookupClient {
    pub fn new() -> Result<Self, String> {
        // TLS needs a crypto provider installed once per process.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let http = reqwest::Client::builder()
            .user_agent(concat!("OpenCrate/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("network: {e}"))?;
        Ok(Self {
            stats: std::sync::Mutex::new(Vec::new()),
            http,
            mb: Limiter::new(MB_GAP),
            itunes: Limiter::new(ITUNES_GAP),
            deezer: Limiter::new(DEEZER_GAP),
            discogs: Limiter::new(DISCOGS_GAP),
        })
    }

    fn record(
        &self,
        source: &str,
        started: std::time::Instant,
        res: &Result<Vec<ArtResult>, String>,
    ) {
        let outcome = res
            .as_ref()
            .map(|r| r.iter().map(|a| a.confidence).max())
            .map_err(|_| ());
        self.record_outcome(source, started, outcome);
    }

    /// Same for tag lookups.
    fn record_tags(
        &self,
        source: &str,
        started: std::time::Instant,
        res: &Result<Vec<TagResult>, String>,
    ) {
        let outcome = res
            .as_ref()
            .map(|r| r.iter().map(|a| a.confidence).max())
            .map_err(|_| ());
        self.record_outcome(source, started, outcome);
    }

    /// `outcome`: `Err` = the source failed; `Ok(best)` = the best
    /// confidence it found (`None` = no results).
    fn record_outcome(
        &self,
        source: &str,
        started: std::time::Instant,
        outcome: Result<Option<Confidence>, ()>,
    ) {
        let Ok(mut stats) = self.stats.lock() else {
            return;
        };
        let at = match stats.iter().position(|s| s.source == source) {
            Some(i) => i,
            None => {
                stats.push(SourceStat {
                    source: source.to_string(),
                    ..Default::default()
                });
                stats.len() - 1
            }
        };
        let s = &mut stats[at];
        s.asked += 1;
        s.total_ms += started.elapsed().as_millis() as u64;
        match outcome {
            Err(()) => s.failed += 1,
            Ok(Some(Confidence::Exact)) => s.exact += 1,
            Ok(Some(_)) => s.maybe += 1,
            Ok(None) => s.none += 1,
        }
    }

    /// The per-source numbers since the last call, then start again.
    pub fn take_stats(&self) -> Vec<SourceStat> {
        self.stats
            .lock()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default()
    }

    /// Cover candidates for a track, best first; only plausible matches, at
    /// most `MAX_RESULTS`. Sources run in order (iTunes, Deezer, Discogs,
    /// MusicBrainz) and later ones are skipped once an exact match is found.
    /// A failing source is logged and skipped; only if every source that ran
    /// failed is this an error.
    pub async fn find_art(&self, q: &Query, sources: &Sources) -> Result<Vec<ArtResult>, String> {
        let mut results: Vec<ArtResult> = Vec::new();
        let mut tally = Tally::default();
        let has_exact = |r: &[ArtResult]| r.iter().any(|r| r.confidence == Confidence::Exact);

        if sources.itunes {
            let started = std::time::Instant::now();
            let res = self.itunes(q).await;
            self.record("itunes", started, &res);
            collect("iTunes", q, res, &mut results, &mut tally);
        }
        if sources.deezer && !has_exact(&results) {
            let started = std::time::Instant::now();
            let res = self.deezer(q).await;
            self.record("deezer", started, &res);
            collect("Deezer", q, res, &mut results, &mut tally);
        }
        if let Some(token) = sources.discogs_token.as_deref()
            && !has_exact(&results)
        {
            let started = std::time::Instant::now();
            let res = self.discogs(q, token).await;
            self.record("discogs", started, &res);
            collect("Discogs", q, res, &mut results, &mut tally);
        }
        if sources.musicbrainz && !has_exact(&results) {
            let started = std::time::Instant::now();
            let res = self.musicbrainz(q).await;
            self.record("musicbrainz", started, &res);
            collect("MusicBrainz", q, res, &mut results, &mut tally);
        }

        if tally.ran > 0 && tally.failed == tally.ran {
            return Err(format!(
                "Could not reach any cover source ({})",
                tally.last_error
            ));
        }

        // The same cover often comes from several sources: keep the first.
        let mut seen = std::collections::HashSet::new();
        results.retain(|r| seen.insert(r.image_url.clone()));
        // Best confidence first (Exact > Maybe); within it, results from the
        // album the track's tags name. The sort is stable, so otherwise the
        // order of the sources stays.
        results.sort_by_key(|r| {
            (
                std::cmp::Reverse(r.confidence),
                std::cmp::Reverse(same_album(q, &r.candidate)),
            )
        });
        results.truncate(MAX_RESULTS);
        Ok(results)
    }

    /// Tag candidates (album, year, label, genre) for a track. Sources run in
    /// order (iTunes, Discogs with a token, MusicBrainz) and later ones are
    /// skipped once the best results cover every wanted field. Within a
    /// source, results from the track's own album come first. Only if every
    /// source that ran failed is this an error. The flag says whether every
    /// source asked did answer (only then is the result worth keeping).
    pub async fn find_tags(
        &self,
        q: &Query,
        sources: &Sources,
        wants: TagWants,
    ) -> Result<(Vec<TagResult>, bool), String> {
        let mut results: Vec<TagResult> = Vec::new();
        let mut tally = Tally::default();
        // Own-album results first within one source (stable sort).
        let own_album_first = |mut r: Vec<TagResult>| {
            r.sort_by_key(|t| std::cmp::Reverse(same_album(q, &t.candidate)));
            r
        };

        if sources.itunes {
            let started = std::time::Instant::now();
            let res = self.itunes_tags(q).await.map(own_album_first);
            self.record_tags("itunes", started, &res);
            collect("iTunes", q, res, &mut results, &mut tally);
        }
        if let Some(token) = sources.discogs_token.as_deref()
            && !wants.covered_by(&results)
        {
            let started = std::time::Instant::now();
            let res = self.discogs_tags(q, token).await.map(own_album_first);
            self.record_tags("discogs", started, &res);
            collect("Discogs", q, res, &mut results, &mut tally);
        }
        if sources.musicbrainz && !wants.covered_by(&results) {
            let started = std::time::Instant::now();
            let res = self.musicbrainz_tags(q).await.map(own_album_first);
            self.record_tags("musicbrainz", started, &res);
            collect("MusicBrainz", q, res, &mut results, &mut tally);
        }

        if tally.ran > 0 && tally.failed == tally.ran {
            return Err(format!(
                "Could not reach any tag source ({})",
                tally.last_error
            ));
        }
        Ok((results, tally.failed == 0))
    }

    async fn itunes_tags(&self, q: &Query) -> Result<Vec<TagResult>, String> {
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit=10",
            percent_encode(&q.terms())
        );
        let Some(bytes) = self.fetch(&url, Some(&self.itunes), None).await? else {
            return Ok(Vec::new());
        };
        parse_itunes_tags(&bytes, q)
    }

    async fn discogs_tags(&self, q: &Query, token: &str) -> Result<Vec<TagResult>, String> {
        let auth = discogs_auth(token)?;
        let mut out = Vec::new();
        let mut searches = vec![discogs_url(q, false)];
        if !q.album.is_empty() {
            searches.push(discogs_url(q, true));
        }
        for url in searches {
            if let Some(bytes) = self.fetch(&url, Some(&self.discogs), Some(&auth)).await? {
                out.extend(parse_discogs_tags(&bytes, q)?);
            }
            if out.iter().any(|r| r.confidence == Confidence::Exact) {
                break;
            }
        }
        Ok(out)
    }

    /// One recording search; the release title and date come with it (no
    /// label, which would need a request per release).
    async fn musicbrainz_tags(&self, q: &Query) -> Result<Vec<TagResult>, String> {
        let url = format!(
            "https://musicbrainz.org/ws/2/recording?query={}&fmt=json&limit=5",
            percent_encode(&mb_query(q))
        );
        let Some(bytes) = self.fetch(&url, Some(&self.mb), None).await? else {
            return Ok(Vec::new());
        };
        parse_musicbrainz_tags(&bytes, q)
    }

    /// Check a Discogs token; returns the account's user name.
    pub async fn test_discogs_token(&self, token: &str) -> Result<String, String> {
        let auth = discogs_auth(token)?;
        let bytes = self
            .fetch(
                "https://api.discogs.com/oauth/identity",
                Some(&self.discogs),
                Some(&auth),
            )
            .await?
            .ok_or("Discogs did not answer")?;
        parse_discogs_identity(&bytes)
    }

    /// Download an image over https, refusing anything bigger than `max_bytes`.
    pub async fn download(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        if !url.starts_with("https://") {
            return Err("only https downloads are allowed".into());
        }
        let mut resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("download failed: {e}"))?
            .error_for_status()
            .map_err(|e| format!("download failed: {e}"))?;
        if resp.content_length().is_some_and(|n| n > max_bytes as u64) {
            return Err("image is too large".into());
        }
        // Read in chunks so a server that lies about the length is still cut off.
        let mut data = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("download failed: {e}"))?
        {
            if data.len() + chunk.len() > max_bytes {
                return Err("image is too large".into());
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    }

    /// GET a URL. `Ok(None)` means 404. Waits on `limiter` before each
    /// attempt; on 429 / 503 waits a little and tries once more, then gives
    /// up with an error. 401 is reported as a rejected token (only Discogs
    /// sends an `Authorization` header). `auth` is never logged.
    async fn fetch(
        &self,
        url: &str,
        limiter: Option<&Limiter>,
        auth: Option<&HeaderValue>,
    ) -> Result<Option<Vec<u8>>, String> {
        use reqwest::StatusCode;
        for attempt in 0..2 {
            if let Some(l) = limiter {
                l.wait().await;
            }
            let mut req = self.http.get(url);
            if let Some(a) = auth {
                req = req.header(AUTHORIZATION, a.clone());
            }
            let resp = req.send().await.map_err(|e| format!("network: {e}"))?;
            let status = resp.status();
            if status == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if status == StatusCode::UNAUTHORIZED && auth.is_some() {
                return Err("Discogs rejected the token".into());
            }
            // 403 without a token is how iTunes says "slow down".
            if matches!(
                status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
            ) || (status == StatusCode::FORBIDDEN && auth.is_none())
            {
                if attempt == 0 {
                    match limiter {
                        // The next `wait` sleeps, for every worker.
                        Some(l) if status == StatusCode::FORBIDDEN => l.pause(BLOCKED_WAIT).await,
                        _ => tokio::time::sleep(RETRY_WAIT).await,
                    }
                    continue;
                }
                return Err("the service is busy, try again later".into());
            }
            let resp = resp
                .error_for_status()
                .map_err(|e| format!("network: {e}"))?;
            let bytes = resp.bytes().await.map_err(|e| format!("network: {e}"))?;
            return Ok(Some(bytes.to_vec()));
        }
        // Not reachable: the second attempt always returns above.
        Err("the service is busy, try again later".into())
    }

    async fn get_bytes(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        self.fetch(url, None, None).await
    }

    async fn itunes(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit=10",
            percent_encode(&q.terms())
        );
        let Some(bytes) = self.fetch(&url, Some(&self.itunes), None).await? else {
            return Ok(Vec::new());
        };
        parse_itunes(&bytes, q)
    }

    async fn deezer(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let url = format!(
            "https://api.deezer.com/search?q={}&limit=10",
            percent_encode(&deezer_query(q))
        );
        let Some(bytes) = self.fetch(&url, Some(&self.deezer), None).await? else {
            return Ok(Vec::new());
        };
        parse_deezer(&bytes, q)
    }

    async fn discogs(&self, q: &Query, token: &str) -> Result<Vec<ArtResult>, String> {
        let auth = discogs_auth(token)?;
        let mut out = Vec::new();
        // First by artist + track; if that finds no exact match and the track
        // has an album tag, also by artist + release title.
        let mut searches = vec![discogs_url(q, false)];
        if !q.album.is_empty() {
            searches.push(discogs_url(q, true));
        }
        for url in searches {
            if let Some(bytes) = self.fetch(&url, Some(&self.discogs), Some(&auth)).await? {
                out.extend(parse_discogs(&bytes, q)?);
            }
            if out.iter().any(|r| r.confidence == Confidence::Exact) {
                break;
            }
        }
        Ok(out)
    }

    async fn musicbrainz(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let url = format!(
            "https://musicbrainz.org/ws/2/recording?query={}&fmt=json&limit=5",
            percent_encode(&mb_query(q))
        );
        let Some(bytes) = self.fetch(&url, Some(&self.mb), None).await? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (candidate, release_id) in parse_musicbrainz(&bytes)? {
            let confidence = judge(q, &candidate);
            if confidence == Confidence::No {
                continue;
            }
            let image_url = format!("https://coverartarchive.org/release/{release_id}/front-500");
            // 404 means the release has no art: skip quietly.
            match self.get_bytes(&image_url).await {
                Ok(Some(_)) => out.push(ArtResult {
                    source: "musicbrainz",
                    candidate,
                    image_url,
                    confidence,
                }),
                Ok(None) => {}
                Err(e) => log::warn!("Cover Art Archive: {e}"),
            }
            if out.len() >= MAX_RESULTS {
                break;
            }
        }
        Ok(out)
    }
}

/// Add one source's outcome to the running results and tally.
fn collect<T>(
    name: &str,
    q: &Query,
    res: Result<Vec<T>, String>,
    results: &mut Vec<T>,
    tally: &mut Tally,
) {
    tally.ran += 1;
    match res {
        Ok(r) => results.extend(r),
        Err(e) => {
            log::warn!("{name} lookup for {} - {}: {e}", q.artist, q.title);
            tally.failed += 1;
            tally.last_error = format!("{name}: {e}");
        }
    }
}

/// The `Authorization` header for Discogs. Marked sensitive so reqwest never
/// prints its value in debug output.
fn discogs_auth(token: &str) -> Result<HeaderValue, String> {
    let mut v = HeaderValue::from_str(&format!("Discogs token={}", token.trim()))
        .map_err(|_| "the Discogs token has invalid characters".to_string())?;
    v.set_sensitive(true);
    Ok(v)
}

fn discogs_url(q: &Query, by_album: bool) -> String {
    let mut url = String::from("https://api.discogs.com/database/search?type=release");
    if !q.artist.is_empty() {
        url.push_str(&format!("&artist={}", percent_encode(&q.artist)));
    }
    if by_album {
        url.push_str(&format!("&release_title={}", percent_encode(&q.album)));
    } else {
        url.push_str(&format!("&track={}", percent_encode(&q.title)));
    }
    url.push_str("&per_page=8");
    url
}

/// Deezer search text: `artist:"A" track:"T"`, or plain terms without artist.
fn deezer_query(q: &Query) -> String {
    // Quotes would end the quoted part early.
    let clean = |s: &str| s.replace('"', " ");
    if q.artist.is_empty() {
        clean(&q.title)
    } else {
        format!(
            "artist:\"{}\" track:\"{}\"",
            clean(&q.artist),
            clean(&q.title)
        )
    }
}

/// Percent-encode everything except unreserved characters (RFC 3986).
fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Lucene query: recording:"title" AND artist:"artist" (quotes escaped).
fn mb_query(q: &Query) -> String {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut s = format!("recording:\"{}\"", esc(&q.title));
    if !q.artist.is_empty() {
        s.push_str(&format!(" AND artist:\"{}\"", esc(&q.artist)));
    }
    s
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// iTunes JSON -> plausible results with a large image URL.
fn parse_itunes(json: &[u8], q: &Query) -> Result<Vec<ArtResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("iTunes reply: {e}"))?;
    let mut out = Vec::new();
    for item in v
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let art = str_field(item, "artworkUrl100");
        if !art.starts_with("https://") {
            continue;
        }
        let candidate = Candidate {
            artist: str_field(item, "artistName"),
            title: str_field(item, "trackName"),
            album: str_field(item, "collectionName"),
        };
        let confidence = judge(q, &candidate);
        if confidence == Confidence::No {
            continue;
        }
        out.push(ArtResult {
            source: "itunes",
            candidate,
            image_url: art.replace("100x100bb", "1000x1000bb"),
            confidence,
        });
    }
    Ok(out)
}

/// MusicBrainz recording search JSON -> (candidate, release id) pairs, one per
/// release of each recording.
fn parse_musicbrainz(json: &[u8]) -> Result<Vec<(Candidate, String)>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("MusicBrainz reply: {e}"))?;
    let mut out = Vec::new();
    for rec in v
        .get("recordings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // "artist-credit" is a list of {name, joinphrase?, artist{...}}.
        let artist: String = rec
            .get("artist-credit")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|c| format!("{}{}", str_field(c, "name"), str_field(c, "joinphrase")))
            .collect();
        let title = str_field(rec, "title");
        for rel in rec
            .get("releases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = str_field(rel, "id");
            if id.is_empty() {
                continue;
            }
            out.push((
                Candidate {
                    artist: artist.clone(),
                    title: title.clone(),
                    album: str_field(rel, "title"),
                },
                id,
            ));
        }
    }
    Ok(out)
}

/// Deezer search JSON -> plausible results with a large cover URL.
fn parse_deezer(json: &[u8], q: &Query) -> Result<Vec<ArtResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("Deezer reply: {e}"))?;
    if let Some(err) = v.get("error") {
        return Err(format!("Deezer: {}", str_field(err, "message")));
    }
    let mut out = Vec::new();
    for item in v
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let album = item.get("album").unwrap_or(&Value::Null);
        let art = [str_field(album, "cover_xl"), str_field(album, "cover_big")]
            .into_iter()
            // Deezer's "no cover" URLs have an empty id ("/cover//").
            .find(|u| u.starts_with("https://") && !u.contains("/cover//"));
        let Some(image_url) = art else { continue };
        let candidate = Candidate {
            artist: item
                .get("artist")
                .map(|a| str_field(a, "name"))
                .unwrap_or_default(),
            title: str_field(item, "title"),
            album: str_field(album, "title"),
        };
        let confidence = judge(q, &candidate);
        if confidence == Confidence::No {
            continue;
        }
        out.push(ArtResult {
            source: "deezer",
            candidate,
            image_url,
            confidence,
        });
    }
    Ok(out)
}

/// Discogs names a second artist of the same name "Name (2)": drop that.
fn strip_discogs_suffix(name: &str) -> &str {
    if let Some(rest) = name.strip_suffix(')')
        && let Some((head, num)) = rest.rsplit_once(" (")
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
    {
        return head;
    }
    name
}

/// Discogs release search JSON -> results. Discogs searches releases, not
/// songs, so only the artist and album are judged: the candidate carries the
/// queried title. At most `Maybe`, unless the release is the track's own
/// album and the artist matches exactly.
fn parse_discogs(json: &[u8], q: &Query) -> Result<Vec<ArtResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("Discogs reply: {e}"))?;
    let mut out = Vec::new();
    for item in v
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let image_url = str_field(item, "cover_image");
        // No cover: Discogs sends a ".../spacer.gif" placeholder.
        if !image_url.starts_with("https://") || image_url.contains("spacer.gif") {
            continue;
        }
        // "Artist - Release title".
        let full = str_field(item, "title");
        let Some((artist, album)) = full.split_once(" - ") else {
            continue;
        };
        let candidate = Candidate {
            artist: strip_discogs_suffix(artist.trim()).to_string(),
            title: q.title.clone(),
            album: album.trim().to_string(),
        };
        let confidence = match judge(q, &candidate) {
            Confidence::No => continue,
            Confidence::Exact if same_album(q, &candidate) => Confidence::Exact,
            _ => Confidence::Maybe,
        };
        out.push(ArtResult {
            source: "discogs",
            candidate,
            image_url,
            confidence,
        });
    }
    Ok(out)
}

/// The first four digits of a date ("2001-03-12T08:00:00Z", "2001") as a year.
fn year_of(date: &str) -> Option<i32> {
    let head = date.trim().get(..4)?;
    head.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| head.parse().ok())
        .flatten()
        .filter(|y| *y > 0)
}

/// A JSON array of strings -> the strings.
fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}

/// iTunes JSON -> tag results for plausible songs (album, genre, year).
fn parse_itunes_tags(json: &[u8], q: &Query) -> Result<Vec<TagResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("iTunes reply: {e}"))?;
    let mut out = Vec::new();
    for item in v
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let candidate = Candidate {
            artist: str_field(item, "artistName"),
            title: str_field(item, "trackName"),
            album: str_field(item, "collectionName"),
        };
        let confidence = judge(q, &candidate);
        if confidence == Confidence::No {
            continue;
        }
        out.push(TagResult {
            source: "itunes",
            album: candidate.album.clone(),
            year: year_of(&str_field(item, "releaseDate")),
            label: String::new(),
            genre: str_field(item, "primaryGenreName"),
            candidate,
            confidence,
        });
    }
    Ok(out)
}

/// Discogs release search JSON -> tag results. Same judging as
/// `parse_discogs` (Exact only for the track's own album). The genre is the
/// first style ("Deep House"), else the first genre ("Electronic").
fn parse_discogs_tags(json: &[u8], q: &Query) -> Result<Vec<TagResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("Discogs reply: {e}"))?;
    let mut out = Vec::new();
    for item in v
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let full = str_field(item, "title");
        let Some((artist, album)) = full.split_once(" - ") else {
            continue;
        };
        let candidate = Candidate {
            artist: strip_discogs_suffix(artist.trim()).to_string(),
            title: q.title.clone(),
            album: album.trim().to_string(),
        };
        let confidence = match judge(q, &candidate) {
            Confidence::No => continue,
            Confidence::Exact if same_album(q, &candidate) => Confidence::Exact,
            _ => Confidence::Maybe,
        };
        // "year" is a string ("2001") in search results; accept a number too.
        let year = match item.get("year") {
            Some(Value::String(s)) => year_of(s),
            Some(Value::Number(n)) => n.as_i64().and_then(|n| i32::try_from(n).ok()),
            _ => None,
        };
        let genre = str_list(item, "style")
            .into_iter()
            .chain(str_list(item, "genre"))
            .next()
            .unwrap_or_default();
        out.push(TagResult {
            source: "discogs",
            album: candidate.album.clone(),
            year,
            label: str_list(item, "label")
                .into_iter()
                .next()
                .unwrap_or_default(),
            genre,
            candidate,
            confidence,
        });
    }
    Ok(out)
}

/// MusicBrainz recording search JSON -> one tag result per plausible
/// recording. A recording is on many releases (singles, albums, compilations,
/// reissues up to today), so taking each release's own date would give
/// random years: the year is the recording's FIRST release (the original),
/// else the earliest release date, and the album is the release named like
/// the track's own album tag, else the earliest dated release.
fn parse_musicbrainz_tags(json: &[u8], q: &Query) -> Result<Vec<TagResult>, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("MusicBrainz reply: {e}"))?;
    let mut out = Vec::new();
    for rec in v
        .get("recordings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let artist: String = rec
            .get("artist-credit")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|c| format!("{}{}", str_field(c, "name"), str_field(c, "joinphrase")))
            .collect();
        let title = str_field(rec, "title");
        let confidence = judge(
            q,
            &Candidate {
                artist: artist.clone(),
                title: title.clone(),
                album: String::new(),
            },
        );
        if confidence == Confidence::No {
            continue;
        }
        // (release title, year of its date) for every release.
        let releases: Vec<(String, Option<i32>)> = rec
            .get("releases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|r| (str_field(r, "title"), year_of(&str_field(r, "date"))))
            .collect();
        let earliest = releases
            .iter()
            .filter_map(|(t, y)| y.map(|y| (y, t)))
            .min_by_key(|(y, _)| *y);
        let year = year_of(&str_field(rec, "first-release-date")).or(earliest.map(|(y, _)| y));
        let named_like_track_album = releases.iter().find(|(t, _)| {
            same_album(
                q,
                &Candidate {
                    artist: String::new(),
                    title: String::new(),
                    album: t.clone(),
                },
            )
        });
        let album = named_like_track_album
            .map(|(t, _)| t.clone())
            .or_else(|| earliest.map(|(_, t)| t.clone()))
            .or_else(|| releases.first().map(|(t, _)| t.clone()))
            .unwrap_or_default();
        out.push(TagResult {
            source: "musicbrainz",
            album: album.clone(),
            year,
            label: String::new(),
            genre: String::new(),
            candidate: Candidate {
                artist,
                title,
                album,
            },
            confidence,
        });
    }
    Ok(out)
}

/// `/oauth/identity` JSON -> the user name.
fn parse_discogs_identity(json: &[u8]) -> Result<String, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| format!("Discogs reply: {e}"))?;
    let name = str_field(&v, "username");
    if name.is_empty() {
        Err("Discogs did not return a user name".into())
    } else {
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> Query {
        krate_core::lookup::build("Daft Punk", "One More Time", "Discovery")
    }

    #[test]
    fn itunes_parses_and_upsizes() {
        let json = br#"{"resultCount":2,"results":[
          {"artistName":"Daft Punk","trackName":"One More Time","collectionName":"Discovery",
           "artworkUrl100":"https://is1.mzstatic.com/image/x/100x100bb.jpg"},
          {"artistName":"Someone Else","trackName":"Other","collectionName":"Z",
           "artworkUrl100":"https://is1.mzstatic.com/image/y/100x100bb.jpg"}]}"#;
        let r = parse_itunes(json, &query()).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].source, "itunes");
        assert!(r[0].image_url.ends_with("/1000x1000bb.jpg"));
        assert_eq!(r[0].confidence, Confidence::Exact);
    }

    #[test]
    fn itunes_bad_json_is_error() {
        assert!(parse_itunes(b"nope", &query()).is_err());
    }

    #[test]
    fn musicbrainz_parses_releases() {
        let json = br#"{"recordings":[{"title":"One More Time",
          "artist-credit":[{"name":"Daft","joinphrase":" & "},{"name":"Punk"}],
          "releases":[{"id":"abc-1","title":"Discovery"},{"id":"abc-2","title":"Singles"}]},
          {"title":"No releases"}]}"#;
        let r = parse_musicbrainz(json).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0.artist, "Daft & Punk");
        assert_eq!(r[1].1, "abc-2");
    }

    #[test]
    fn deezer_parses_and_skips_missing_covers() {
        let json = br#"{"data":[
          {"title":"One More Time","artist":{"name":"Daft Punk"},
           "album":{"title":"Discovery","cover_big":"https://cdn/big.jpg","cover_xl":"https://cdn/xl.jpg"}},
          {"title":"One More Time","artist":{"name":"Daft Punk"},
           "album":{"title":"No cover","cover_xl":"https://cdn/images/cover//1000x1000.jpg"}},
          {"title":"One More Time","artist":{"name":"Other"},
           "album":{"title":"X","cover_xl":"https://cdn/o.jpg"}}]}"#;
        let r = parse_deezer(json, &query()).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].source, "deezer");
        assert_eq!(r[0].image_url, "https://cdn/xl.jpg");
        assert_eq!(r[0].confidence, Confidence::Exact);
        assert!(parse_deezer(br#"{"error":{"message":"busy"}}"#, &query()).is_err());
    }

    #[test]
    fn deezer_query_forms() {
        assert_eq!(
            deezer_query(&query()),
            "artist:\"Daft Punk\" track:\"One More Time\""
        );
        let q = krate_core::lookup::build("", "Some Song", "Alb");
        assert_eq!(deezer_query(&q), "Some Song");
    }

    #[test]
    fn discogs_exact_only_for_same_album() {
        let json = br#"{"results":[
          {"title":"Daft Punk - Discovery","cover_image":"https://i.discogs.com/a.jpg","thumb":"https://i.discogs.com/t.jpg"},
          {"title":"Daft Punk (2) - Singles","cover_image":"https://i.discogs.com/b.jpg"},
          {"title":"Daft Punk - Nocover","cover_image":"https://st.discogs.com/x/images/spacer.gif"},
          {"title":"Somebody - Discovery","cover_image":"https://i.discogs.com/c.jpg"},
          {"title":"no separator","cover_image":"https://i.discogs.com/d.jpg"}]}"#;
        let r = parse_discogs(json, &query()).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].confidence, Confidence::Exact);
        assert_eq!(r[0].candidate.album, "Discovery");
        assert_eq!(r[1].confidence, Confidence::Maybe);
        assert_eq!(r[1].candidate.artist, "Daft Punk");
        assert_eq!(r[1].source, "discogs");
    }

    #[test]
    fn discogs_identity_and_url() {
        assert_eq!(
            parse_discogs_identity(br#"{"id":1,"username":"dj"}"#).unwrap(),
            "dj"
        );
        assert!(parse_discogs_identity(b"{}").is_err());
        let u = discogs_url(&query(), true);
        assert!(u.contains("artist=Daft%20Punk") && u.contains("release_title=Discovery"));
        assert!(!u.contains("token"));
        assert!(discogs_auth("abc").is_ok());
    }

    #[test]
    fn lucene_query_escapes_quotes() {
        let mut q = query();
        q.title = "Say \"Hi\"".into();
        assert_eq!(
            mb_query(&q),
            "recording:\"Say \\\"Hi\\\"\" AND artist:\"Daft Punk\""
        );
    }

    #[test]
    fn itunes_tags_parse() {
        let json = br#"{"results":[
          {"artistName":"Daft Punk","trackName":"One More Time","collectionName":"Discovery",
           "primaryGenreName":"Dance","releaseDate":"2001-03-12T08:00:00Z"},
          {"artistName":"Someone Else","trackName":"Other","collectionName":"Z",
           "primaryGenreName":"Pop","releaseDate":"2010-01-01T08:00:00Z"}]}"#;
        let r = parse_itunes_tags(json, &query()).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].album, "Discovery");
        assert_eq!(r[0].genre, "Dance");
        assert_eq!(r[0].year, Some(2001));
        assert_eq!(r[0].confidence, Confidence::Exact);
        assert!(parse_itunes_tags(b"nope", &query()).is_err());
    }

    #[test]
    fn discogs_tags_parse() {
        let json = br#"{"results":[
          {"title":"Daft Punk - Discovery","year":"2001","label":["Virgin","Labels"],
           "genre":["Electronic"],"style":["House","Disco"]},
          {"title":"Daft Punk (2) - Singles","year":2005,"label":[],"genre":["Electronic"]},
          {"title":"Somebody - Discovery","year":"2001"},
          {"title":"no separator"}]}"#;
        let r = parse_discogs_tags(json, &query()).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].confidence, Confidence::Exact);
        assert_eq!(
            (r[0].year, r[0].label.as_str(), r[0].genre.as_str()),
            (Some(2001), "Virgin", "House")
        );
        assert_eq!(r[1].confidence, Confidence::Maybe);
        assert_eq!(
            (r[1].year, r[1].label.as_str(), r[1].genre.as_str()),
            (Some(2005), "", "Electronic")
        );
    }

    #[test]
    fn musicbrainz_tags_parse() {
        // A recording is on many releases; the year is the first release's,
        // the album the one named like the track's album tag.
        let json = br#"{"recordings":[{"title":"One More Time","first-release-date":"2000-04-03",
          "artist-credit":[{"name":"Daft Punk"}],
          "releases":[{"id":"9","title":"Now 4","date":"2001-11-01"},
                      {"id":"1","title":"Discovery","date":"2001-03-12"},
                      {"id":"2","title":"Singles"},
                      {"id":"4","title":"Reissue","date":"2024-01-01"}]},
          {"title":"Other Song","artist-credit":[{"name":"Daft Punk"}],
           "releases":[{"id":"3","title":"X","date":"2000"}]}]}"#;
        let r = parse_musicbrainz_tags(json, &query()).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].album.as_str(), r[0].year), ("Discovery", Some(2000)));

        // Without an album tag or a first-release date: the earliest release.
        let no_album = krate_core::lookup::build("Daft Punk", "One More Time", "");
        let json = br#"{"recordings":[{"title":"One More Time",
          "artist-credit":[{"name":"Daft Punk"}],
          "releases":[{"title":"Reissue","date":"2024-01-01"},{"title":"Discovery","date":"2001-03-12"}]}]}"#;
        let r = parse_musicbrainz_tags(json, &no_album).unwrap();
        assert_eq!((r[0].album.as_str(), r[0].year), ("Discovery", Some(2001)));
    }

    #[test]
    fn years_and_coverage() {
        assert_eq!(year_of("2001-03-12"), Some(2001));
        assert_eq!(year_of("20"), None);
        assert_eq!(year_of("abcd"), None);
        let q = query();
        let one = parse_itunes_tags(
            br#"{"results":[{"artistName":"Daft Punk","trackName":"One More Time",
            "collectionName":"Discovery","primaryGenreName":"Dance","releaseDate":"2001-03-12T08:00:00Z"}]}"#,
            &q,
        )
        .unwrap();
        let wants = TagWants {
            album: true,
            year: true,
            genre: true,
            label: false,
        };
        assert!(wants.covered_by(&one));
        assert!(
            !TagWants {
                label: true,
                ..wants
            }
            .covered_by(&one)
        );
        assert!(!wants.covered_by(&[]));
    }

    #[test]
    fn percent_encoding() {
        assert_eq!(percent_encode("a b&é"), "a%20b%26%C3%A9");
    }
}

/// Live check against the real services (needs internet), run by hand:
/// `cargo test -p krate --lib live_lookup -- --ignored --nocapture`
#[cfg(test)]
mod live {
    use super::*;
    use krate_core::lookup::build;

    #[tokio::test]
    #[ignore = "uses the network"]
    async fn live_lookup() {
        let client = LookupClient::new().unwrap();
        for (artist, title) in [
            ("Daft Punk", "01 - One More Time [www.site.com]"),
            ("Moderat", "A New Error (Extended Mix)"),
            ("", "Bicep - Glue"),
            ("Nobody At All", "Zzzxqv Unfindable Song"),
        ] {
            let q = build(artist, title, "");
            let t = std::time::Instant::now();
            let r = client.find_art(&q, &Sources::default()).await;
            println!(
                "\n{artist:?} / {title:?} -> query {:?} / {:?} ({} ms)",
                q.artist,
                q.title,
                t.elapsed().as_millis()
            );
            match r {
                Ok(list) if list.is_empty() => println!("  no results"),
                Ok(list) => {
                    for a in list {
                        println!(
                            "  {:?} {} | {} - {} | {}",
                            a.confidence,
                            a.source,
                            a.candidate.artist,
                            a.candidate.title,
                            a.image_url
                        );
                    }
                }
                Err(e) => println!("  ERROR {e}"),
            }
        }
    }

    #[tokio::test]
    #[ignore = "uses the network"]
    async fn live_tags() {
        let client = LookupClient::new().unwrap();
        let wants = TagWants {
            album: true,
            year: true,
            label: true,
            genre: true,
        };
        for (artist, title, album) in [
            ("Daft Punk", "One More Time", ""),
            ("Moderat", "A New Error", ""),
            ("Nobody At All", "Zzzxqv Unfindable Song", ""),
        ] {
            let q = build(artist, title, album);
            match client.find_tags(&q, &Sources::default(), wants).await {
                Ok((list, _)) if list.is_empty() => println!("{artist} / {title}: no results"),
                Ok((list, _)) => {
                    for t in list {
                        println!(
                            "{artist} / {title}: {:?} {} | album {:?} year {:?} label {:?} genre {:?}",
                            t.confidence, t.source, t.album, t.year, t.label, t.genre
                        );
                    }
                }
                Err(e) => println!("{artist} / {title}: ERROR {e}"),
            }
        }
    }
}
