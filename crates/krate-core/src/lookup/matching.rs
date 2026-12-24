//! How well does an online result match the track we searched for?
//!
//! Search services return near-misses, so a result is only trusted when its
//! own artist and title agree with the cleaned query.

use super::query::{Query, build};

/// A result from a search service, reduced to what we compare.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub artist: String,
    pub title: String,
    pub album: String,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Not the same song.
    No,
    /// Probably the same song: shown for the user to confirm.
    Maybe,
    /// Artist and title agree exactly (after cleaning): safe to apply
    /// automatically when the user has allowed that.
    Exact,
}

/// Lowercase, accents and punctuation removed, "&" read as "and", so
/// "Beyoncé & Jay-Z" equals "beyonce and jay z".
fn norm(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        let c = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            '&' => {
                out.push_str(" and ");
                continue;
            }
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

enum ArtistMatch {
    /// One side has no artist.
    Unknown,
    Same,
    /// One names the other plus more ("A, B" vs "A").
    Contains,
    Different,
}

fn artist_match(a: &str, b: &str) -> ArtistMatch {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return ArtistMatch::Unknown;
    }
    if a == b {
        return ArtistMatch::Same;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if format!(" {long} ").contains(&format!(" {short} ")) {
        ArtistMatch::Contains
    } else {
        ArtistMatch::Different
    }
}

/// Whether the result is from the album the track's tags name (when both
/// say). Used to rank results: the same song is on singles, albums and
/// compilations, each with its own cover.
pub fn same_album(q: &Query, c: &Candidate) -> bool {
    let (a, b) = (norm(&q.album), norm(&c.album));
    !a.is_empty() && !b.is_empty() && (a == b || a.starts_with(&b) || b.starts_with(&a))
}

/// Judge one result against the query.
pub fn judge(q: &Query, c: &Candidate) -> Confidence {
    // The result's title may carry a mix part too; compare base titles.
    let result = build(&c.artist, &c.title, &c.album);
    if q.title.is_empty() || norm(&q.title) != norm(&result.title) {
        return Confidence::No;
    }
    // "Original Mix" is what a title without a mix means.
    let mix_of = |m: &Option<String>| {
        m.as_deref()
            .map(norm)
            .filter(|m| m != "original mix" && m != "original")
    };
    // A mix on only one side counts as different: a plain "Title" is not
    // its "(12 Mix)", and their covers often differ.
    let mix_differs = mix_of(&q.mix) != mix_of(&result.mix);
    match artist_match(&q.artist, &c.artist) {
        ArtistMatch::Different => Confidence::No,
        ArtistMatch::Same if !mix_differs => Confidence::Exact,
        // Another mix, extra artists, or no artist to compare: confirm.
        _ => Confidence::Maybe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(artist: &str, title: &str) -> Candidate {
        Candidate {
            artist: artist.into(),
            title: title.into(),
            album: String::new(),
        }
    }

    #[test]
    fn exact_ignores_case_accents_and_mix_text() {
        let q = build("Beyoncé & Jay-Z", "Crazy In Love (Original Mix)", "");
        let c = cand("beyonce and jay z", "Crazy in Love");
        assert_eq!(judge(&q, &c), Confidence::Exact);
    }

    #[test]
    fn different_title_is_no() {
        let q = build("Foo", "Bar", "");
        assert_eq!(judge(&q, &cand("Foo", "Baz")), Confidence::No);
    }

    #[test]
    fn extra_artists_need_confirming() {
        let q = build("Foo", "Bar", "");
        assert_eq!(judge(&q, &cand("Foo, Qux", "Bar")), Confidence::Maybe);
    }

    #[test]
    fn different_artist_same_title_is_no() {
        let q = build("Foo", "Bar", "");
        assert_eq!(judge(&q, &cand("Someone Else", "Bar")), Confidence::No);
    }

    #[test]
    fn plain_title_is_not_exact_for_a_mix() {
        let q = build("Foo", "Bar", "");
        assert_eq!(judge(&q, &cand("Foo", "Bar (12 Mix)")), Confidence::Maybe);
        // "Original Mix" means the same as no mix.
        assert_eq!(
            judge(&q, &cand("Foo", "Bar (Original Mix)")),
            Confidence::Exact
        );
    }

    #[test]
    fn album_match_is_recognised() {
        let q = build("Foo", "Bar", "Discovery (Deluxe)");
        let mut c = cand("Foo", "Bar");
        c.album = "Discovery".into();
        assert!(same_album(&q, &c));
        c.album = "Other".into();
        assert!(!same_album(&q, &c));
    }

    #[test]
    fn other_mix_needs_confirming() {
        let q = build("Foo", "Bar (Dub Mix)", "");
        assert_eq!(
            judge(&q, &cand("Foo", "Bar (Radio Edit)")),
            Confidence::Maybe
        );
    }
}
