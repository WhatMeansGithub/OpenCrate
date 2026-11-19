//! Library cleanup: Smart Fixes, Genre/Artist cleanup. This module only
//! *computes* proposed changes (read-only); applying them is a separate
//! step that writes audio file tags and the Engine DJ database.

pub mod apply;
pub mod artwork_apply;
pub mod text;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{ParsedLibrary, Track};

/// A field of a track that cleanup can change. All are text except
/// `Year`, which is handled as its digits ("2017", "" for none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Remixer,
    Comment,
    Year,
}

impl Field {
    /// The text fields (what the text fixes and renames work on).
    pub const TEXT: [Field; 7] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::Genre,
        Field::Label,
        Field::Remixer,
        Field::Comment,
    ];
    pub const ALL: [Field; 8] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::Genre,
        Field::Label,
        Field::Remixer,
        Field::Comment,
        Field::Year,
    ];

    /// The track's value. `Cow` ("clone on write") lets the text fields
    /// be borrowed while the year is turned into a new string.
    pub fn get(self, t: &Track) -> Cow<'_, str> {
        match self {
            Field::Title => Cow::Borrowed(&t.title),
            Field::Artist => Cow::Borrowed(&t.artist),
            Field::Album => Cow::Borrowed(&t.album),
            Field::Genre => Cow::Borrowed(&t.genre),
            Field::Label => Cow::Borrowed(&t.label),
            Field::Remixer => Cow::Borrowed(&t.remixer),
            Field::Comment => Cow::Borrowed(&t.comment),
            Field::Year => Cow::Owned(t.year.map(|y| y.to_string()).unwrap_or_default()),
        }
    }
}

/// The Smart Fixes, as shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fix {
    FixCasing,
    ReplaceWithSpace {
        chars: Vec<char>,
    },
    FixEncoded,
    ExtractArtist,
    /// A " - Label" suffix on the title that matches the track's label.
    RemoveLabelSuffix,
    ExtractRemixer,
    RemoveGarbage,
    RemovePromo,
    RemoveNumberPrefix,
    /// `whole_comment`: a comment containing a URL is cleared entirely
    /// (such comments are nearly always ads), not just the URL removed.
    RemoveUrls {
        #[serde(default)]
        whole_comment: bool,
    },
    AddMixParentheses,
    TidySpacing,
    /// Dates in the file's tags that apps can't read ("25-08-2017"): the
    /// year they contain goes into the file and the library.
    RepairDates,
}

/// One field change on one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: Field,
    pub before: String,
    pub after: String,
    /// Which fixes contributed to this change (their `kind` names, e.g.
    /// "fix_casing"), so the UI can filter by fix. Empty for renames.
    #[serde(default)]
    pub by: Vec<String>,
    /// What the file itself says, when it differs from the library and
    /// is what the change repairs (e.g. the date "25-08-2017").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_before: Option<String>,
}

/// All proposed changes for one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackFix {
    /// The audio file; identifies the track across apps.
    pub location: String,
    /// "Artist - Title" as it is now, for display.
    pub display: String,
    pub changes: Vec<FieldChange>,
}

/// Run one fix over a library and return the tracks it would change.
pub fn scan(fix: &Fix, library: &ParsedLibrary) -> Vec<TrackFix> {
    scan_all(std::slice::from_ref(fix), library)
}

/// Run several fixes over a library. They're applied one after another to
/// each track (in a fixed order that makes sense, e.g. repair garbage
/// before fixing casing), and each change shows the original value and the
/// final result.
pub fn scan_all(fixes: &[Fix], library: &ParsedLibrary) -> Vec<TrackFix> {
    let mut ordered: Vec<&Fix> = fixes.iter().collect();
    ordered.sort_by_key(|f| order(f));
    let mut out = Vec::new();
    for (_, original) in &library.tracks {
        let mut working = original.clone();
        let mut by: HashMap<Field, Vec<String>> = HashMap::new();
        let mut file_before: HashMap<Field, String> = HashMap::new();
        for fix in &ordered {
            for change in fix_track(fix, &working) {
                by.entry(change.field)
                    .or_default()
                    .push(fix.kind_name().to_string());
                if let Some(file) = change.file_before {
                    file_before.insert(change.field, file);
                }
                set_field(&mut working, change.field, change.after);
            }
        }
        // A change counts if the library value changes, or if the file
        // needs repairing even though the library is already right.
        let changed: Vec<Field> = Field::ALL
            .into_iter()
            .filter(|f| f.get(original) != f.get(&working) || file_before.contains_key(f))
            .collect();
        let changes: Vec<FieldChange> = changed
            .into_iter()
            .map(|field| FieldChange {
                field,
                before: field.get(original).into_owned(),
                after: field.get(&working).into_owned(),
                by: by.remove(&field).unwrap_or_default(),
                file_before: file_before.remove(&field),
            })
            .collect();
        if !changes.is_empty() {
            out.push(TrackFix {
                location: original.location.clone(),
                display: display(original),
                changes,
            });
        }
    }
    out.sort_by_key(|f| f.display.to_lowercase());
    out
}

impl Fix {
    /// The fix's `kind` as serialised (matches the UI's ids).
    pub fn kind_name(&self) -> &'static str {
        match self {
            Fix::FixCasing => "fix_casing",
            Fix::ReplaceWithSpace { .. } => "replace_with_space",
            Fix::FixEncoded => "fix_encoded",
            Fix::ExtractArtist => "extract_artist",
            Fix::RemoveLabelSuffix => "remove_label_suffix",
            Fix::ExtractRemixer => "extract_remixer",
            Fix::RemoveGarbage => "remove_garbage",
            Fix::RemovePromo => "remove_promo",
            Fix::RemoveNumberPrefix => "remove_number_prefix",
            Fix::RemoveUrls { .. } => "remove_urls",
            Fix::AddMixParentheses => "add_mix_parentheses",
            Fix::TidySpacing => "tidy_spacing",
            Fix::RepairDates => "repair_dates",
        }
    }
}

/// Position of a fix in the combined run: repair text first, then remove
/// junk, then restructure, then cosmetics. Dates are separate from the
/// text fields, so their place doesn't matter.
fn order(fix: &Fix) -> u8 {
    match fix {
        Fix::RepairDates => 0,
        Fix::RemoveGarbage => 0,
        Fix::FixEncoded => 1,
        Fix::RemovePromo => 2,
        Fix::RemoveUrls { .. } => 3,
        Fix::ReplaceWithSpace { .. } => 4,
        Fix::RemoveNumberPrefix => 5,
        Fix::ExtractArtist => 6,
        Fix::RemoveLabelSuffix => 7,
        Fix::AddMixParentheses => 8,
        Fix::ExtractRemixer => 9,
        Fix::FixCasing => 10,
        Fix::TidySpacing => 11,
    }
}

pub(crate) fn set_field(t: &mut Track, field: Field, value: String) {
    match field {
        Field::Title => t.title = value,
        Field::Artist => t.artist = value,
        Field::Album => t.album = value,
        Field::Genre => t.genre = value,
        Field::Label => t.label = value,
        Field::Remixer => t.remixer = value,
        Field::Comment => t.comment = value,
        Field::Year => t.year = value.trim().parse().ok().filter(|y| *y > 0),
    }
}

fn fix_track(fix: &Fix, t: &Track) -> Vec<FieldChange> {
    use Field::*;
    let mut changes = Vec::new();
    let mut set = |field: Field, after: String| {
        let before = field.get(t);
        if after != before {
            changes.push(FieldChange {
                field,
                before: before.into_owned(),
                after,
                by: Vec::new(),
                file_before: None,
            });
        }
    };
    // Apply a text function to the listed fields (skipping empty ones).
    let mut each = |fields: &[Field], f: &dyn Fn(&str) -> String| {
        for &field in fields {
            let value = field.get(t);
            if !value.is_empty() {
                set(field, f(&value));
            }
        }
    };
    match fix {
        Fix::FixCasing => each(&[Title, Artist, Album, Remixer, Label], &|v| {
            if text::is_single_case(v) {
                text::title_case(v)
            } else {
                v.to_string()
            }
        }),
        Fix::ReplaceWithSpace { chars } => each(&[Title, Artist, Album], &|v| {
            text::replace_with_space(v, chars)
        }),
        Fix::FixEncoded => each(&Field::TEXT, &text::decode_entities),
        Fix::RemoveGarbage => each(&Field::TEXT, &text::fix_garbage),
        Fix::RemovePromo => each(&Field::TEXT, &text::remove_promo),
        Fix::RemoveUrls { whole_comment } => {
            each(
                &[Title, Artist, Album, Genre, Label, Remixer],
                &text::remove_urls,
            );
            if *whole_comment && text::has_url(&t.comment) {
                set(Comment, String::new());
            } else {
                each(&[Comment], &text::remove_urls);
            }
        }
        Fix::TidySpacing => each(&Field::TEXT, &text::tidy),
        Fix::RemoveNumberPrefix => each(&[Title], &|v| text::remove_number_prefix(v, None)),
        // Only when the artist has its own field: in "Artist - Title Remix"
        // the dash separates the artist, not the mix name.
        Fix::AddMixParentheses => {
            if !t.artist.trim().is_empty() {
                each(&[Title], &text::add_mix_parentheses)
            }
        }
        Fix::ExtractArtist => {
            if t.artist.trim().is_empty() {
                if let Some((artist, title)) = text::split_artist_title(&t.title) {
                    set(Artist, artist);
                    set(Title, title);
                }
            } else if let Some(title) = text::remove_repeated_artist(&t.title, &t.artist) {
                set(Title, title);
            }
        }
        Fix::RemoveLabelSuffix => {
            if let Some(title) = text::remove_label_suffix(&t.title, &t.label, &t.album) {
                set(Title, title);
            }
        }
        Fix::ExtractRemixer => {
            if t.remixer.trim().is_empty()
                && let Some(remixer) = text::remixer_from_title(&t.title)
            {
                set(Remixer, remixer);
            }
        }
        Fix::RepairDates => {
            if let Some(change) = repair_dates(t) {
                changes.push(change);
            }
        }
    }
    changes
}

/// The Year change that repairs the file's broken dates, if it has any.
/// The year found in a broken recording date becomes the track's year;
/// with none there (e.g. only the original-release date is broken), the
/// library's year stays and only the file is repaired. Reads the file.
fn repair_dates(t: &Track) -> Option<FieldChange> {
    let bad = crate::audio::id3_dates::bad_dates(Path::new(&t.location)).ok()?;
    if bad.is_empty() {
        return None;
    }
    let before = Field::Year.get(t).into_owned();
    let after = bad
        .iter()
        .filter(|b| b.is_year())
        .find_map(|b| b.year)
        .map(|y| y.to_string())
        .unwrap_or_else(|| before.clone());
    let file_before = bad
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(FieldChange {
        field: Field::Year,
        before,
        after,
        by: Vec::new(),
        file_before: Some(file_before),
    })
}

/// A distinct value of a field (e.g. a genre) and how many tracks use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValueCount {
    pub value: String,
    pub count: usize,
}

/// Every distinct non-empty value of `field`, with counts, sorted by value.
pub fn values(field: Field, library: &ParsedLibrary) -> Vec<ValueCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, t) in &library.tracks {
        let v = field.get(t);
        let v = v.trim();
        if !v.is_empty() {
            *counts.entry(v.to_string()).or_default() += 1;
        }
    }
    let mut out: Vec<ValueCount> = counts
        .into_iter()
        .map(|(value, count)| ValueCount { value, count })
        .collect();
    out.sort_by_key(|v| v.value.to_lowercase());
    out
}

/// Rename (or, with an empty `to`, clear) the given values of `field` on
/// every track that has one of them - e.g. merge "Electro" and "Electronica"
/// into "Electronic".
pub fn rename(field: Field, from: &[String], to: &str, library: &ParsedLibrary) -> Vec<TrackFix> {
    let to = to.trim();
    let mut out = Vec::new();
    for (_, t) in &library.tracks {
        let value = field.get(t);
        let current = value.trim();
        if from.iter().any(|f| f.trim() == current) && current != to {
            out.push(TrackFix {
                location: t.location.clone(),
                display: display(t),
                changes: vec![FieldChange {
                    field,
                    before: value.to_string(),
                    after: to.to_string(),
                    by: Vec::new(),
                    file_before: None,
                }],
            });
        }
    }
    out.sort_by_key(|f| f.display.to_lowercase());
    out
}

fn display(t: &Track) -> String {
    match (t.artist.is_empty(), t.title.is_empty()) {
        (false, false) => format!("{} - {}", t.artist, t.title),
        (true, false) => t.title.clone(),
        _ => Path::new(&t.location)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(tracks: &[(&str, &str, &str)]) -> ParsedLibrary {
        ParsedLibrary {
            tracks: tracks
                .iter()
                .enumerate()
                .map(|(i, (artist, title, genre))| {
                    (
                        i.to_string(),
                        Track {
                            location: format!("/m/{i}.mp3"),
                            artist: artist.to_string(),
                            title: title.to_string(),
                            genre: genre.to_string(),
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            playlists: vec![],
        }
    }

    #[test]
    fn scan_reports_only_changed_fields() {
        let l = lib(&[
            ("", "Caniche - Moaning Slow", ""),
            ("A", "Fine", ""),
            ("", "No dash", ""),
        ]);
        let fixes = scan(&Fix::ExtractArtist, &l);
        assert_eq!(fixes.len(), 1);
        assert_eq!(
            fixes[0].changes,
            vec![
                FieldChange {
                    field: Field::Title,
                    before: "Caniche - Moaning Slow".into(),
                    after: "Moaning Slow".into(),
                    by: vec!["extract_artist".into()],
                    file_before: None,
                },
                FieldChange {
                    field: Field::Artist,
                    before: "".into(),
                    after: "Caniche".into(),
                    by: vec!["extract_artist".into()],
                    file_before: None,
                },
            ]
        );
    }

    #[test]
    fn combined_fixes_chain_in_a_sensible_order() {
        // Garbage repair must run before casing, and number removal before
        // artist extraction.
        let l = lib(&[
            ("", "01 - CANICHE - MOANING SLOW", ""),
            ("", "cafÃ© del mar", ""),
        ]);
        let fixes = scan_all(
            &[
                Fix::FixCasing,
                Fix::ExtractArtist,
                Fix::RemoveGarbage,
                Fix::RemoveNumberPrefix,
            ],
            &l,
        );
        let by_title: std::collections::HashMap<&str, &TrackFix> = fixes
            .iter()
            .map(|f| {
                (
                    f.changes
                        .iter()
                        .find(|c| c.field == Field::Title)
                        .unwrap()
                        .before
                        .as_str(),
                    f,
                )
            })
            .collect();
        let a = by_title["01 - CANICHE - MOANING SLOW"];
        assert_eq!(
            a.changes
                .iter()
                .map(|c| (c.field, c.after.as_str()))
                .collect::<Vec<_>>(),
            [(Field::Title, "Moaning Slow"), (Field::Artist, "Caniche")]
        );
        let b = by_title["cafÃ© del mar"];
        assert_eq!(b.changes[0].after, "Café del Mar");
    }

    #[test]
    fn genre_values_and_merge() {
        let l = lib(&[
            ("a", "1", "Electro"),
            ("b", "2", "Electronica"),
            ("c", "3", "House"),
            ("d", "4", "Electro"),
        ]);
        let v = values(Field::Genre, &l);
        assert_eq!(
            v.iter()
                .map(|v| (v.value.as_str(), v.count))
                .collect::<Vec<_>>(),
            [("Electro", 2), ("Electronica", 1), ("House", 1)]
        );
        let merge = rename(
            Field::Genre,
            &["Electro".into(), "Electronica".into()],
            "Electronic",
            &l,
        );
        assert_eq!(merge.len(), 3);
        assert!(merge.iter().all(|f| f.changes[0].after == "Electronic"));
        let clear = rename(Field::Genre, &["House".into()], "", &l);
        assert_eq!(clear[0].changes[0].after, "");
    }

    #[test]
    fn url_fix_clears_whole_comment_only_when_asked() {
        let mut library = lib(&[("A", "Song", "")]);
        library.tracks[0].1.comment = "Ripped with fre:ac, visit freac.org for more!".into();
        let comment_after = |whole_comment| {
            let fixes = scan(&Fix::RemoveUrls { whole_comment }, &library);
            fixes[0]
                .changes
                .iter()
                .find(|c| c.field == Field::Comment)
                .unwrap()
                .after
                .clone()
        };
        assert_eq!(comment_after(true), "");
        assert_eq!(comment_after(false), "Ripped with fre:ac, visit for more!");
    }
}
