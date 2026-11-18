//! Online cover-art lookup: iTunes Search first, then MusicBrainz + Cover
//! Art Archive. No scraping, no accounts. The JSON handling is in small pure
//! functions (tested below); the network code only fetches bytes.

use krate_core::lookup::{Candidate, Confidence, Query, judge};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

/// One possible cover for a track.
#[derive(Debug, Clone)]
pub struct ArtResult {
    /// "itunes" or "musicbrainz".
    pub source: &'static str,
    pub candidate: Candidate,
    pub image_url: String,
    pub confidence: Confidence,
}

const MAX_RESULTS: usize = 5;
/// MusicBrainz allows 1 request per second.
const MB_GAP: Duration = Duration::from_millis(1100);

pub struct LookupClient {
    http: reqwest::Client,
    /// When the next MusicBrainz request may start. A tokio `Mutex` (not
    /// std's) because we hold it across an `.await` while sleeping.
    mb_next: Mutex<Instant>,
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
            http,
            mb_next: Mutex::new(Instant::now()),
        })
    }

    /// Cover candidates for a track, best first; only plausible matches, at
    /// most five. A failing source is logged and skipped.
    pub async fn find_art(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let mut results = Vec::new();

        match self.itunes(q).await {
            Ok(r) => results.extend(r),
            Err(e) => log::warn!("iTunes lookup for {} - {}: {e}", q.artist, q.title),
        }

        if !results.iter().any(|r| r.confidence == Confidence::Exact) {
            match self.musicbrainz(q).await {
                Ok(r) => results.extend(r),
                Err(e) => log::warn!("MusicBrainz lookup for {} - {}: {e}", q.artist, q.title),
            }
        }

        // Stable sort, best confidence first (Exact > Maybe).
        // Best confidence first; within it, results from the album the track's
        // tags name (stable sort: otherwise the service's own order stays).
        results.sort_by_key(|r| {
            (
                std::cmp::Reverse(r.confidence),
                std::cmp::Reverse(krate_core::lookup::same_album(q, &r.candidate)),
            )
        });
        results.truncate(MAX_RESULTS);
        Ok(results)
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

    async fn get_bytes(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("network: {e}"))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let resp = resp
            .error_for_status()
            .map_err(|e| format!("network: {e}"))?;
        let bytes = resp.bytes().await.map_err(|e| format!("network: {e}"))?;
        Ok(Some(bytes.to_vec()))
    }

    async fn itunes(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit=10",
            percent_encode(&q.terms())
        );
        let Some(bytes) = self.get_bytes(&url).await? else {
            return Ok(Vec::new());
        };
        parse_itunes(&bytes, q)
    }

    async fn musicbrainz(&self, q: &Query) -> Result<Vec<ArtResult>, String> {
        let url = format!(
            "https://musicbrainz.org/ws/2/recording?query={}&fmt=json&limit=5",
            percent_encode(&mb_query(q))
        );
        self.mb_wait().await;
        let Some(bytes) = self.get_bytes(&url).await? else {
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

    /// Wait until at least a second has passed since the last MusicBrainz request.
    async fn mb_wait(&self) {
        let mut next = self.mb_next.lock().await;
        let now = Instant::now();
        if *next > now {
            tokio::time::sleep_until(*next).await;
        }
        *next = Instant::now() + MB_GAP;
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
    fn lucene_query_escapes_quotes() {
        let mut q = query();
        q.title = "Say \"Hi\"".into();
        assert_eq!(
            mb_query(&q),
            "recording:\"Say \\\"Hi\\\"\" AND artist:\"Daft Punk\""
        );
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
            let r = client.find_art(&q).await;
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
}
