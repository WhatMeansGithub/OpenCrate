//! Online tag lookup, pure part: merge what the services found for one
//! track and plan which fields to change. Nothing here touches the network
//! or a file; the result becomes Tidy `FieldChange`s that go through Tidy's
//! normal preview / backup / write pipeline.
//!
//! Rules: only album, year, label and genre are ever filled; a field the
//! lookup didn't return is never cleared; title and artist are never touched.

use super::Confidence;
use crate::cleanup::text::tidy;
use crate::cleanup::{Field, FieldChange};
use serde::{Deserialize, Serialize};

/// Which tracks' fields may be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagMode {
    /// Only fields that are empty today (the default).
    FillEmpty,
    /// Also replace values that differ (never with an empty value).
    Overwrite,
}

/// What one service said about the track.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagInput {
    pub source: String,
    pub confidence: Confidence,
    pub album: String,
    pub year: Option<i32>,
    pub label: String,
    pub genre: String,
}

/// The merged answer for a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagSuggestion {
    /// The services that contributed, comma separated ("itunes, discogs").
    pub source: String,
    pub album: String,
    pub year: Option<i32>,
    pub label: String,
    pub genre: String,
    /// Every contributing result was an Exact match.
    pub exact: bool,
}

/// What the track has today.
#[derive(Debug, Clone, Default)]
pub struct CurrentTags {
    pub album: String,
    pub year: Option<i32>,
    pub label: String,
    pub genre: String,
}

/// Merge results field by field. Only results of the best confidence count
/// (a Maybe never fills a gap an Exact left); within them, the first
/// non-empty value in source order wins. `None` when nothing usable.
pub fn merge(results: &[TagInput]) -> Option<TagSuggestion> {
    let best = results
        .iter()
        .map(|r| r.confidence)
        .max()
        .filter(|c| *c != Confidence::No)?;
    let mut s = TagSuggestion {
        source: String::new(),
        album: String::new(),
        year: None,
        label: String::new(),
        genre: String::new(),
        exact: best == Confidence::Exact,
    };
    let mut used: Vec<&str> = Vec::new();
    for r in results.iter().filter(|r| r.confidence == best) {
        let mut took = false;
        // `fill` copies `new` into `slot` only if the slot is still empty.
        let mut fill = |slot: &mut String, new: &str| {
            let new = tidy(new);
            if slot.is_empty() && !new.is_empty() {
                *slot = new;
                took = true;
            }
        };
        fill(&mut s.album, &r.album);
        fill(&mut s.label, &r.label);
        fill(&mut s.genre, &r.genre);
        if s.year.is_none() && r.year.is_some_and(valid_year) {
            s.year = r.year;
            took = true;
        }
        if took && !used.contains(&r.source.as_str()) {
            used.push(&r.source);
        }
    }
    if used.is_empty() {
        return None;
    }
    s.source = used.join(", ");
    Some(s)
}

/// The current calendar year (UTC), from the system clock.
fn current_year() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    1970 + (secs / 31_556_952) as i32
}

fn valid_year(y: i32) -> bool {
    (1900..=current_year() + 1).contains(&y)
}

/// The changes to make for one track. Skips fields not asked for, empty
/// suggestions, implausible years and values that wouldn't change anything.
pub fn plan_changes(
    current: &CurrentTags,
    suggestion: &TagSuggestion,
    fields: &[Field],
    mode: TagMode,
) -> Vec<FieldChange> {
    let by = vec![format!("lookup_{}", first_source(&suggestion.source))];
    let mut out = Vec::new();
    // Text fields share one rule; `now` is what the track has.
    let mut text = |field: Field, now: &str, new: &str| {
        let new = tidy(new);
        if !fields.contains(&field) || new.is_empty() {
            return;
        }
        let now_t = tidy(now);
        let wanted = now_t.is_empty() || (mode == TagMode::Overwrite && !same_text(&now_t, &new));
        if wanted {
            out.push(change(field, now, new, &by));
        }
    };
    text(Field::Album, &current.album, &suggestion.album);
    text(Field::Label, &current.label, &suggestion.label);
    text(Field::Genre, &current.genre, &suggestion.genre);
    if fields.contains(&Field::Year)
        && let Some(y) = suggestion.year.filter(|y| valid_year(*y))
    {
        let wanted = match current.year.filter(|y| *y > 0) {
            None => true,
            Some(now) => mode == TagMode::Overwrite && now != y,
        };
        if wanted {
            let before = current
                .year
                .filter(|y| *y > 0)
                .map(|y| y.to_string())
                .unwrap_or_default();
            out.push(change(Field::Year, before, y.to_string(), &by));
        }
    }
    out
}

fn change(field: Field, before: impl ToString, after: String, by: &[String]) -> FieldChange {
    FieldChange {
        field,
        before: before.to_string(),
        after,
        by: by.to_vec(),
        file_before: None,
    }
}

/// Equal ignoring case: replacing "Techno" by "techno" is only noise.
fn same_text(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// "itunes, discogs" -> "itunes" (the `by` tag names one source).
fn first_source(s: &str) -> &str {
    s.split(',').next().unwrap_or(s).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(
        source: &str,
        c: Confidence,
        album: &str,
        year: Option<i32>,
        label: &str,
        genre: &str,
    ) -> TagInput {
        TagInput {
            source: source.into(),
            confidence: c,
            album: album.into(),
            year,
            label: label.into(),
            genre: genre.into(),
        }
    }

    #[test]
    fn merge_takes_first_non_empty_per_field() {
        let r = [
            input(
                "itunes",
                Confidence::Exact,
                "Discovery",
                Some(2001),
                "",
                "Dance",
            ),
            input(
                "discogs",
                Confidence::Exact,
                "Discovery (Remaster)",
                Some(2002),
                "Virgin",
                "House",
            ),
        ];
        let s = merge(&r).unwrap();
        assert_eq!(s.album, "Discovery");
        assert_eq!(s.year, Some(2001));
        assert_eq!(s.label, "Virgin");
        assert_eq!(s.genre, "Dance");
        assert_eq!(s.source, "itunes, discogs");
        assert!(s.exact);
    }

    #[test]
    fn merge_ignores_lower_confidence_and_nothing() {
        let r = [
            input("itunes", Confidence::Maybe, "Other", Some(1999), "L", "G"),
            input("discogs", Confidence::Exact, "Real", None, "", ""),
        ];
        let s = merge(&r).unwrap();
        assert_eq!(s.album, "Real");
        assert_eq!(s.label, "");
        assert_eq!(s.source, "discogs");
        assert!(merge(&[]).is_none());
        assert!(merge(&[input("x", Confidence::No, "A", None, "", "")]).is_none());
        assert!(merge(&[input("x", Confidence::Exact, "", None, "", "")]).is_none());
        let m = merge(&[input("x", Confidence::Maybe, "A", None, "", "")]).unwrap();
        assert!(!m.exact);
    }

    fn sugg() -> TagSuggestion {
        TagSuggestion {
            source: "itunes, discogs".into(),
            album: "Discovery".into(),
            year: Some(2001),
            label: "Virgin".into(),
            genre: "House".into(),
            exact: true,
        }
    }

    const ALL: [Field; 4] = [Field::Album, Field::Year, Field::Label, Field::Genre];

    #[test]
    fn fill_empty_only_fills_gaps() {
        let cur = CurrentTags {
            album: "My Album".into(),
            year: None,
            label: " ".into(),
            genre: "Techno".into(),
        };
        let c = plan_changes(&cur, &sugg(), &ALL, TagMode::FillEmpty);
        let fields: Vec<_> = c.iter().map(|c| c.field).collect();
        assert_eq!(fields, vec![Field::Label, Field::Year]);
        assert_eq!(c[1].after, "2001");
        assert_eq!(c[1].before, "");
        assert_eq!(c[0].by, vec!["lookup_itunes".to_string()]);
    }

    #[test]
    fn overwrite_replaces_differing_but_not_case_or_empty() {
        let cur = CurrentTags {
            album: "discovery".into(),
            year: Some(1999),
            label: "Old".into(),
            genre: "Techno".into(),
        };
        let c = plan_changes(&cur, &sugg(), &ALL, TagMode::Overwrite);
        let fields: Vec<_> = c.iter().map(|c| c.field).collect();
        assert_eq!(fields, vec![Field::Label, Field::Genre, Field::Year]);
        assert_eq!(c[2].before, "1999");
        // An empty suggestion never clears.
        let mut s = sugg();
        s.label = String::new();
        s.year = None;
        let c = plan_changes(&cur, &s, &ALL, TagMode::Overwrite);
        assert!(
            c.iter()
                .all(|c| c.field != Field::Label && c.field != Field::Year)
        );
    }

    #[test]
    fn only_requested_fields_and_sane_years() {
        let cur = CurrentTags::default();
        let c = plan_changes(&cur, &sugg(), &[Field::Genre], TagMode::FillEmpty);
        assert_eq!(c.len(), 1);
        let mut s = sugg();
        s.year = Some(1850);
        assert!(plan_changes(&cur, &s, &[Field::Year], TagMode::FillEmpty).is_empty());
        s.year = Some(current_year() + 5);
        assert!(plan_changes(&cur, &s, &[Field::Year], TagMode::FillEmpty).is_empty());
        s.year = Some(current_year() + 1);
        assert_eq!(
            plan_changes(&cur, &s, &[Field::Year], TagMode::FillEmpty).len(),
            1
        );
    }

    #[test]
    fn whitespace_is_tidied() {
        let mut s = sugg();
        s.genre = "  Deep   House ".into();
        let c = plan_changes(
            &CurrentTags::default(),
            &s,
            &[Field::Genre],
            TagMode::FillEmpty,
        );
        assert_eq!(c[0].after, "Deep House");
    }
}
