//! Search queries built from a track's own tags.

use std::sync::LazyLock;

use regex::Regex;

use crate::cleanup::text;

/// What to search for. Every string is already cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub artist: String,
    /// The title without mix / featuring parts ("Jumpin'").
    pub title: String,
    /// The mix part, lowercased ("extended mix"); None for a plain title.
    pub mix: Option<String>,
    pub album: String,
}

impl Query {
    /// Text for a free-text search box (iTunes).
    pub fn terms(&self) -> String {
        format!("{} {}", self.artist, self.title).trim().to_string()
    }

    /// Enough to search with: a title and either an artist or an album.
    pub fn is_usable(&self) -> bool {
        !self.title.is_empty() && (!self.artist.is_empty() || !self.album.is_empty())
    }
}

/// The cleaning Tidy's Smart fixes apply, minus anything that rewrites
/// meaning (no casing, no mix parentheses): only what hurts a search.
fn clean(s: &str) -> String {
    let s = text::decode_entities(s);
    let s = text::fix_garbage(&s);
    let s = text::strip_invisible(&s);
    let s = text::remove_urls(&s);
    let s = text::remove_promo(&s);
    text::tidy(&s)
}

static MIX_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\s*[\(\[]([^\)\]]*\b(?:remix|rmx|mix|edit|re-?edit|dub|rework|bootleg|version|vip|instrumental|refix|flip|remaster(?:ed)?)\b[^\)\]]*)[\)\]]",
    )
    .expect("valid regex")
});
static FEATURING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*[\(\[]\s*(?:feat\.?|ft\.?|featuring)\s[^\)\]]*[\)\]]").expect("valid regex")
});

/// Split a title into (base title, mix part).
fn split_mix(title: &str) -> (String, Option<String>) {
    // "Title - Extended Mix" is the same as "Title (Extended Mix)".
    let title = text::add_mix_parentheses(title);
    let mix = MIX_GROUP
        .captures_iter(&title)
        .last()
        .map(|c| c[1].trim().to_lowercase());
    let base = MIX_GROUP.replace_all(&title, "");
    let base = FEATURING.replace_all(&base, "");
    (text::tidy(&base), mix)
}

/// Build the query for a track from its raw tags.
pub fn build(artist: &str, title: &str, album: &str) -> Query {
    let mut artist = clean(artist);
    let mut title = clean(title);
    if artist.is_empty() {
        if let Some((a, t)) = text::split_artist_title(&title) {
            artist = a;
            title = t;
        }
    } else if let Some(t) = text::remove_repeated_artist(&title, &artist) {
        title = t;
    }
    title = text::remove_number_prefix(&title, None);
    let (title, mix) = split_mix(&title);
    Query {
        artist,
        title,
        mix,
        album: clean(album),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_junk_and_mix() {
        let q = build(
            "Cristina Lazic",
            "01 - Jumpin' (Extended Mix) [www.beatport.com]",
            "",
        );
        assert_eq!(q.artist, "Cristina Lazic");
        assert_eq!(q.title, "Jumpin'");
        assert_eq!(q.mix.as_deref(), Some("extended mix"));
    }

    #[test]
    fn splits_artist_from_title_when_artist_missing() {
        let q = build("", "Some Artist - Some Song - Original Mix", "");
        assert_eq!(q.artist, "Some Artist");
        assert_eq!(q.title, "Some Song");
        assert_eq!(q.mix.as_deref(), Some("original mix"));
    }

    #[test]
    fn drops_featuring_and_repeated_artist() {
        let q = build("Foo", "Foo - Bar (feat. Baz)", "");
        assert_eq!(q.title, "Bar");
        assert_eq!(q.terms(), "Foo Bar");
    }

    #[test]
    fn unusable_without_artist_or_album() {
        assert!(!build("", "Just A Title", "").is_usable());
        assert!(build("", "Just A Title", "Some Album").is_usable());
    }
}
