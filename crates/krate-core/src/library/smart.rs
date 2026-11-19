//! Smart playlists: a saved set of rules that is evaluated live, never a
//! stored copy of the tracks. A smart playlist belongs to one library
//! (`source_id`) and shows that library's tracks that match.
//! See docs/design/custom-tags.md.
//!
//! Rules arrive from the UI as strings; [`build_where`] checks them and turns
//! them into a SQL fragment with `?` placeholders plus the values to bind
//! (user text never goes into the SQL itself).

use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};
use serde::{Deserialize, Serialize};

use super::{Library, escape_like};
use crate::{Error, Result};

/// One condition, e.g. `bpm between 120 and 128`. All values are strings;
/// `value2` is only used by `between`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartRule {
    pub field: String,
    pub op: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub value2: String,
}

/// A saved smart playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartPlaylist {
    pub id: i64,
    pub source_id: i64,
    pub name: String,
    /// True: every rule must match (AND). False: any rule (OR).
    pub match_all: bool,
    pub rules: Vec<SmartRule>,
    pub position: i64,
    /// How many songs match right now (filled in when listing or saving).
    #[serde(default)]
    pub count: i64,
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

// ---------- musical keys ----------

/// All 24 keys in the order of Engine DJ's key index (the circle of fifths:
/// C, Am, G, Em, ...). Even index = major, odd = minor. Each entry lists the
/// spellings Rekordbox/Engine use (sharps and flats both).
const KEYS: [&[&str]; 24] = [
    &["C"],
    &["Am"],
    &["G"],
    &["Em"],
    &["D"],
    &["Bm"],
    &["A"],
    &["F#m", "Gbm"],
    &["E"],
    &["Dbm", "C#m"],
    &["B"],
    &["Abm", "G#m"],
    &["F#", "Gb"],
    &["Ebm", "D#m"],
    &["Db", "C#"],
    &["Bbm", "A#m"],
    &["Ab", "G#"],
    &["Fm"],
    &["Eb", "D#"],
    &["Cm"],
    &["Bb", "A#"],
    &["Gm"],
    &["F"],
    &["Dm"],
];

/// Position of a key in [`KEYS`], from "Am", "f#m", "A minor", "8A", "08a"...
fn key_index(text: &str) -> Option<usize> {
    let t = text.trim().to_lowercase();
    // Camelot: 1-12 plus A (minor) or B (major). 8B = C major, 8A = A minor.
    if let Some(letter) = t.chars().last().filter(|c| matches!(c, 'a' | 'b'))
        && let Ok(n) = t[..t.len() - 1].parse::<usize>()
        && (1..=12).contains(&n)
    {
        return Some(((n + 4) % 12) * 2 + usize::from(letter == 'a'));
    }
    // A note name: first letter, optional # or b, then minor/major markers.
    let mut chars = t.chars();
    let note = chars.next()?.to_ascii_uppercase();
    let rest: String = chars.collect();
    let rest = rest
        .replace("minor", "m")
        .replace("min", "m")
        .replace("major", "")
        .replace("maj", "")
        .replace(' ', "");
    let name = format!("{note}{rest}");
    KEYS.iter().position(|names| names.contains(&name.as_str()))
}

/// The lower-case spellings (names and Camelot) to look for in the key
/// column for the keys at these indexes.
fn key_spellings(indexes: &[usize]) -> Vec<String> {
    let mut out = Vec::new();
    for &i in indexes {
        for name in KEYS[i] {
            out.push(name.to_lowercase());
        }
        let number = (i / 2 + 7) % 12 + 1;
        let letter = if i % 2 == 1 { 'a' } else { 'b' };
        out.push(format!("{number}{letter}"));
        out.push(format!("{number:02}{letter}"));
    }
    out.sort();
    out.dedup();
    out
}

/// A key and its harmonic neighbours: one step either way round the Camelot
/// wheel, and the relative major/minor.
fn compatible_indexes(i: usize) -> [usize; 4] {
    [i, (i + 2) % 24, (i + 22) % 24, i ^ 1]
}

// ---------- parsing helpers ----------

fn number(label: &str, text: &str) -> Result<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| bad(format!("{label} needs a number")))
}

fn whole_number(label: &str, text: &str) -> Result<i64> {
    text.trim()
        .parse::<i64>()
        .map_err(|_| bad(format!("{label} needs a whole number")))
}

/// "YYYY-MM-DD", checked loosely (dates are compared as text).
fn date(label: &str, text: &str) -> Result<String> {
    let t = text.trim();
    let b = t.as_bytes();
    let ok = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && (1..=12).contains(&t[5..7].parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&t[8..10].parse::<u32>().unwrap_or(0));
    if ok {
        Ok(t.to_string())
    } else {
        Err(bad(format!("{label} needs a date like 2026-03-31")))
    }
}

/// The column and readable name of a text field.
fn text_column(field: &str) -> Option<(&'static str, &'static str)> {
    Some(match field {
        "title" => ("t.title", "Title"),
        "artist" => ("t.artist", "Artist"),
        "album" => ("t.album", "Album"),
        "genre" => ("t.genre", "Genre"),
        "label" => ("t.label", "Label"),
        "comment" => ("t.comment", "Comment"),
        _ => return None,
    })
}

/// SQL (with `?` placeholders) for one rule, appending its values to `args`.
/// `conn` is only used to check that a referenced tag or playlist exists.
fn rule_sql(conn: &Connection, rule: &SmartRule, args: &mut Vec<Value>) -> Result<String> {
    let (op, v, v2) = (rule.op.as_str(), rule.value.as_str(), rule.value2.as_str());
    let unknown_op = |label: &str| bad(format!("{label} can't be checked with {op:?}"));

    if let Some((col, label)) = text_column(&rule.field) {
        let text = || -> Result<String> {
            let t = v.trim();
            if t.is_empty() {
                Err(bad(format!("{label} needs some text")))
            } else {
                Ok(t.to_string())
            }
        };
        // Empty means '' or no value at all.
        let empty = format!("COALESCE({col}, '') = ''");
        return Ok(match op {
            "contains" => {
                args.push(format!("%{}%", escape_like(&text()?)).into());
                format!("{col} LIKE ? ESCAPE '\\'")
            }
            "not_contains" => {
                args.push(format!("%{}%", escape_like(&text()?)).into());
                format!("COALESCE({col}, '') NOT LIKE ? ESCAPE '\\'")
            }
            "starts_with" => {
                args.push(format!("{}%", escape_like(&text()?)).into());
                format!("{col} LIKE ? ESCAPE '\\'")
            }
            "is" => {
                args.push(text()?.to_lowercase().into());
                format!("lower(COALESCE({col}, '')) = ?")
            }
            "not_is" => {
                args.push(text()?.to_lowercase().into());
                format!("lower(COALESCE({col}, '')) <> ?")
            }
            "is_empty" => empty,
            "not_empty" => format!("NOT ({empty})"),
            _ => return Err(unknown_op(label)),
        });
    }

    match rule.field.as_str() {
        "tag" => {
            let id = whole_number("Tag", v)?;
            let known: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)",
                [id],
                |r| r.get(0),
            )?;
            if !known {
                return Err(bad("That tag no longer exists"));
            }
            args.push(id.into());
            let has = "EXISTS (SELECT 1 FROM track_tags tt
                 WHERE tt.path_key = tag_key(t.location) AND tt.tag_id = ?)";
            match op {
                "has" => Ok(has.to_string()),
                "not_has" => Ok(format!("NOT {has}")),
                _ => Err(unknown_op("Tag")),
            }
        }
        "bpm" => match op {
            "between" => {
                let (a, b) = (number("BPM", v)?, number("BPM", v2)?);
                args.push(a.min(b).into());
                args.push(a.max(b).into());
                Ok("t.bpm BETWEEN ? AND ?".into())
            }
            "gte" | "lte" => {
                args.push(number("BPM", v)?.into());
                Ok(format!("t.bpm {} ?", if op == "gte" { ">=" } else { "<=" }))
            }
            "is" => {
                let n = number("BPM", v)?;
                args.push((n - 0.5).into());
                args.push((n + 0.5).into());
                Ok("t.bpm BETWEEN ? AND ?".into())
            }
            _ => Err(unknown_op("BPM")),
        },
        "rating" => {
            let n = whole_number("Rating", v)?;
            if !(0..=5).contains(&n) {
                return Err(bad("Rating is a number from 0 to 5"));
            }
            args.push(n.into());
            let cmp = match op {
                "gte" => ">=",
                "lte" => "<=",
                "is" => "=",
                _ => return Err(unknown_op("Rating")),
            };
            Ok(format!("COALESCE(t.rating, 0) {cmp} ?"))
        }
        "year" => {
            let n = whole_number("Year", v)?;
            args.push(n.into());
            let cmp = match op {
                "gte" => ">=",
                "lte" => "<=",
                "is" => "=",
                _ => return Err(unknown_op("Year")),
            };
            Ok(format!("t.year {cmp} ?"))
        }
        "key" => {
            let parsed = key_index(v);
            let spellings = match (op, parsed) {
                ("is", Some(i)) => key_spellings(&[i]),
                ("compatible", Some(i)) => key_spellings(&compatible_indexes(i)),
                ("is", None) if !v.trim().is_empty() => vec![v.trim().to_lowercase()],
                ("is" | "compatible", _) => {
                    return Err(bad("Key needs a key like Am, F#m or 8A"));
                }
                _ => return Err(unknown_op("Key")),
            };
            let marks = vec!["?"; spellings.len()].join(", ");
            args.extend(spellings.into_iter().map(Value::from));
            Ok(format!("lower(trim(t.musical_key)) IN ({marks})"))
        }
        "date_added" => {
            // Dates are stored as "YYYY-MM-DD" (maybe with a time after).
            let day = "substr(t.date_added, 1, 10)";
            match op {
                "in_last_days" => {
                    let n = whole_number("Days", v)?;
                    if !(0..=36500).contains(&n) {
                        return Err(bad("Days needs a number from 0 to 36500"));
                    }
                    args.push(format!("-{n} days").into());
                    Ok(format!("({day} >= date('now', ?))"))
                }
                "before" | "after" => {
                    args.push(date("Date added", v)?.into());
                    let cmp = if op == "before" { "<" } else { ">" };
                    Ok(format!("(t.date_added IS NOT NULL AND {day} {cmp} ?)"))
                }
                _ => Err(unknown_op("Date added")),
            }
        }
        "in_playlist" => {
            let id = whole_number("Playlist", v)?;
            let ok: Option<bool> = conn
                .query_row(
                    "SELECT is_folder = 0 FROM playlists WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })?;
            match ok {
                None => return Err(bad("That playlist no longer exists")),
                Some(false) => return Err(bad("A folder can't be used here, pick a playlist")),
                Some(true) => {}
            }
            args.push(id.into());
            let inside = "EXISTS (SELECT 1 FROM playlist_tracks pt
                 WHERE pt.track_id = t.id AND pt.playlist_id = ?)";
            match op {
                "in" => Ok(inside.to_string()),
                "not_in" => Ok(format!("NOT {inside}")),
                _ => Err(unknown_op("Playlist")),
            }
        }
        other => Err(bad(format!("Unknown field {other:?}"))),
    }
}

/// Check the rules and build the SQL condition on table alias `t` (tracks),
/// plus the values to bind to its `?` placeholders, in order. No rules means
/// "every track" (`1`).
pub fn build_where(
    conn: &Connection,
    match_all: bool,
    rules: &[SmartRule],
) -> Result<(String, Vec<Value>)> {
    if rules.is_empty() {
        return Ok(("1".into(), Vec::new()));
    }
    let mut args = Vec::new();
    let mut parts = Vec::new();
    for rule in rules {
        parts.push(format!("({})", rule_sql(conn, rule, &mut args)?));
    }
    let joiner = if match_all { " AND " } else { " OR " };
    Ok((format!("({})", parts.join(joiner)), args))
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(bad("A smart playlist needs a name"));
    }
    Ok(name)
}

const SELECT: &str = "SELECT id, source_id, name, match_all, rules, position FROM smart_playlists";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<SmartPlaylist> {
    let rules: String = r.get(4)?;
    Ok(SmartPlaylist {
        id: r.get(0)?,
        source_id: r.get(1)?,
        name: r.get(2)?,
        match_all: r.get(3)?,
        // Rules we can't read (e.g. from a newer version) show as none.
        rules: serde_json::from_str(&rules).unwrap_or_default(),
        position: r.get(5)?,
        count: 0,
    })
}

impl Library {
    /// Smart playlists of one library, or of all when `source_id` is `None`.
    pub fn smart_playlists(&self, source_id: Option<i64>) -> Result<Vec<SmartPlaylist>> {
        let mut stmt = self.conn.prepare(&format!(
            "{SELECT} WHERE (?1 IS NULL OR source_id = ?1) ORDER BY position, id"
        ))?;
        let rows = stmt.query_map([source_id], from_row)?;
        let mut list = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        for sp in &mut list {
            self.fill_count(sp);
        }
        Ok(list)
    }

    /// Set `count` to the playlist's current matches (0 if its rules
    /// can't be evaluated, so one bad playlist doesn't hide the others).
    fn fill_count(&self, sp: &mut SmartPlaylist) {
        sp.count = self
            .count_smart_matches(sp.source_id, sp.match_all, &sp.rules)
            .unwrap_or(0);
    }

    /// The values a text field has in a library, most used first, for the
    /// rule editor's suggestions. Only genre, artist, album and label.
    pub fn smart_field_values(&self, source_id: i64, field: &str) -> Result<Vec<String>> {
        // The column comes from this fixed list, never from the caller's text.
        let column = match field {
            "genre" => "genre",
            "artist" => "artist",
            "album" => "album",
            "label" => "label",
            _ => return Err(bad("No suggestions for that field")),
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {column} FROM tracks WHERE source_id = ?1 AND {column} <> ''
             GROUP BY {column} ORDER BY COUNT(*) DESC, {column} COLLATE NOCASE LIMIT 500"
        ))?;
        let rows = stmt.query_map([source_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// One smart playlist; an error if it doesn't exist.
    pub fn smart_playlist(&self, id: i64) -> Result<SmartPlaylist> {
        // `?` after query_row would give a raw "no rows" error, so map it.
        match self
            .conn
            .query_row(&format!("{SELECT} WHERE id = ?1"), [id], from_row)
        {
            Ok(sp) => Ok(sp),
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                Err(bad("That smart playlist no longer exists"))
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn create_smart_playlist(
        &mut self,
        source_id: i64,
        name: &str,
        match_all: bool,
        rules: &[SmartRule],
    ) -> Result<SmartPlaylist> {
        let name = clean_name(name)?;
        build_where(&self.conn, match_all, rules)?;
        self.conn.execute(
            "INSERT INTO smart_playlists (source_id, name, match_all, rules, position)
             VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(position), -1) + 1
                                      FROM smart_playlists WHERE source_id = ?1))",
            params![source_id, name, match_all, serde_json::to_string(rules)?],
        )?;
        let id = self.conn.last_insert_rowid();
        log::info!("smart playlists: created {name:?} ({id})");
        let mut sp = self.smart_playlist(id)?;
        self.fill_count(&mut sp);
        Ok(sp)
    }

    pub fn update_smart_playlist(
        &mut self,
        id: i64,
        name: &str,
        match_all: bool,
        rules: &[SmartRule],
    ) -> Result<SmartPlaylist> {
        let name = clean_name(name)?;
        build_where(&self.conn, match_all, rules)?;
        let changed = self.conn.execute(
            "UPDATE smart_playlists SET name = ?1, match_all = ?2, rules = ?3 WHERE id = ?4",
            params![name, match_all, serde_json::to_string(rules)?, id],
        )?;
        if changed == 0 {
            return Err(bad("That smart playlist no longer exists"));
        }
        log::info!("smart playlists: updated {name:?} ({id})");
        let mut sp = self.smart_playlist(id)?;
        self.fill_count(&mut sp);
        Ok(sp)
    }

    pub fn delete_smart_playlist(&mut self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM smart_playlists WHERE id = ?1", [id])?;
        log::info!("smart playlists: deleted {id}");
        Ok(())
    }

    /// How many tracks of the source match these rules now (nothing saved).
    pub fn count_smart_matches(
        &self,
        source_id: i64,
        match_all: bool,
        rules: &[SmartRule],
    ) -> Result<i64> {
        let (sql, args) = build_where(&self.conn, match_all, rules)?;
        Ok(self.conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks t WHERE t.source_id = ? AND {sql}"),
            params_from_iter(std::iter::once(Value::from(source_id)).chain(args)),
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{SortColumn, TrackQuery};
    use crate::model::{ParsedLibrary, PlaylistNode, SourceKind, Track};

    fn rule(field: &str, op: &str, value: &str) -> SmartRule {
        SmartRule {
            field: field.into(),
            op: op.into(),
            value: value.into(),
            value2: String::new(),
        }
    }

    fn today_minus(days: i64) -> String {
        crate::util::unix_to_date(crate::util::now_unix() - days * 86400).unwrap()
    }

    /// One source with five tracks of known values.
    fn library() -> (Library, i64) {
        let mut lib = Library::open_in_memory().unwrap();
        let mk = |loc: &str, title: &str, f: &dyn Fn(&mut Track)| {
            let mut t = Track {
                title: title.into(),
                location: loc.into(),
                ..Track::default()
            };
            f(&mut t);
            t
        };
        let tracks = vec![
            mk("/m/a.mp3", "Alpha 100%", &|t| {
                t.artist = "Zed".into();
                t.genre = "House".into();
                t.bpm = Some(124.0);
                t.musical_key = Some("Am".into());
                t.rating = Some(5);
                t.year = Some(2020);
                t.date_added = Some(today_minus(2));
            }),
            mk("/m/b.mp3", "Beta", &|t| {
                t.artist = "Yan".into();
                t.genre = "Techno".into();
                t.bpm = Some(131.5);
                t.musical_key = Some("9A".into());
                t.rating = Some(2);
                t.year = Some(2018);
                t.date_added = Some("2019-05-01".into());
            }),
            mk("/m/c.mp3", "Gamma", &|t| {
                t.bpm = Some(124.4);
                t.musical_key = Some("C".into());
                t.comment = "great".into();
                t.date_added = Some(today_minus(40));
            }),
            mk("/m/d.mp3", "delta", &|t| {
                t.artist = "zed".into();
                t.musical_key = Some("F#m".into());
                t.year = Some(2020);
            }),
            mk("/m/e.mp3", "Epsilon", &|t| {
                t.musical_key = Some("Bb".into());
            }),
        ];
        let parsed = ParsedLibrary {
            tracks: tracks
                .into_iter()
                .enumerate()
                .map(|(i, t)| (i.to_string(), t))
                .collect(),
            playlists: vec![PlaylistNode::Playlist {
                name: "Set".into(),
                tracks: vec![0, 1],
            }],
        };
        let s = lib
            .import(SourceKind::RekordboxXml, "/x/rb.xml", "rb", &parsed, None)
            .unwrap();
        (lib, s.source.id)
    }

    /// Titles of the matching tracks, sorted.
    fn titles(lib: &mut Library, sid: i64, all: bool, rules: Vec<SmartRule>) -> Vec<String> {
        let sp = lib.create_smart_playlist(sid, "x", all, &rules).unwrap();
        let page = lib
            .query_tracks(&TrackQuery {
                smart_id: Some(sp.id),
                sort: SortColumn::Title,
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap();
        let mut t: Vec<String> = page.rows.into_iter().map(|r| r.title).collect();
        t.sort();
        t
    }

    fn one(lib: &mut Library, sid: i64, r: SmartRule) -> Vec<String> {
        titles(lib, sid, true, vec![r])
    }

    #[test]
    fn text_ops() {
        let (mut lib, s) = library();
        assert_eq!(
            one(&mut lib, s, rule("title", "contains", "ALP")),
            ["Alpha 100%"]
        );
        // % is literal, not a wildcard.
        assert_eq!(one(&mut lib, s, rule("title", "contains", "100%")).len(), 1);
        assert!(one(&mut lib, s, rule("title", "contains", "0%a")).is_empty());
        assert_eq!(one(&mut lib, s, rule("artist", "is", "ZED")).len(), 2);
        assert_eq!(one(&mut lib, s, rule("artist", "not_is", "zed")).len(), 3);
        assert_eq!(
            one(&mut lib, s, rule("title", "starts_with", "be")),
            ["Beta"]
        );
        assert_eq!(
            one(&mut lib, s, rule("genre", "not_contains", "house")).len(),
            4
        );
        assert_eq!(one(&mut lib, s, rule("genre", "is_empty", "")).len(), 3);
        assert_eq!(one(&mut lib, s, rule("genre", "not_empty", "")).len(), 2);
        assert_eq!(
            one(&mut lib, s, rule("comment", "contains", "grea")),
            ["Gamma"]
        );
        assert_eq!(one(&mut lib, s, rule("album", "is_empty", "")).len(), 5);
        assert_eq!(one(&mut lib, s, rule("label", "not_empty", "")).len(), 0);
    }

    #[test]
    fn bpm_ops() {
        let (mut lib, s) = library();
        let mut r = rule("bpm", "between", "130");
        r.value2 = "120,5".into(); // swapped bounds and a comma decimal
        assert_eq!(
            titles(&mut lib, s, true, vec![r]),
            ["Alpha 100%", "Gamma"].map(String::from)
        );
        assert_eq!(one(&mut lib, s, rule("bpm", "gte", "131,5")), ["Beta"]);
        assert_eq!(one(&mut lib, s, rule("bpm", "lte", "124")), ["Alpha 100%"]);
        assert_eq!(one(&mut lib, s, rule("bpm", "is", "124")).len(), 2);
    }

    #[test]
    fn rating_and_year() {
        let (mut lib, s) = library();
        assert_eq!(one(&mut lib, s, rule("rating", "gte", "2")).len(), 2);
        assert_eq!(one(&mut lib, s, rule("rating", "is", "0")).len(), 3); // NULL = 0
        assert_eq!(one(&mut lib, s, rule("rating", "lte", "2")).len(), 4);
        assert_eq!(one(&mut lib, s, rule("year", "is", "2020")).len(), 2);
        assert_eq!(one(&mut lib, s, rule("year", "gte", "2019")).len(), 2);
        assert_eq!(one(&mut lib, s, rule("year", "lte", "2018")), ["Beta"]);
    }

    #[test]
    fn key_notations() {
        // Camelot 8A = A minor, 8B = C major, 9A = E minor.
        assert_eq!(key_index("8A"), key_index("Am"));
        assert_eq!(key_index("08b"), key_index("C"));
        assert_eq!(key_index("9A"), key_index("Em"));
        assert_eq!(key_index("1B"), key_index("B"));
        assert_eq!(key_index("12A"), key_index("C#m"));
        assert_eq!(key_index("11A"), key_index("f#m"));
        assert_eq!(key_index("A minor"), key_index("Am"));
        assert_eq!(key_index("Bb"), key_index("A#"));
        assert_eq!(key_index("13A"), None);
        assert_eq!(key_index("H"), None);
        // Every key round-trips through its own Camelot spelling.
        for i in 0..24 {
            for s in key_spellings(&[i]) {
                assert_eq!(key_index(&s), Some(i), "{s}");
            }
        }
    }

    #[test]
    fn key_is_and_compatible() {
        let (mut lib, s) = library();
        // "Am" finds the track stored as "Am"; "9A" finds the one stored as "9A"
        // and also one stored as "Em".
        assert_eq!(one(&mut lib, s, rule("key", "is", "am")), ["Alpha 100%"]);
        assert_eq!(one(&mut lib, s, rule("key", "is", "Em")), ["Beta"]);
        // Around 8A: itself, 9A (Em), 7A (Dm), 8B (C).
        assert_eq!(
            one(&mut lib, s, rule("key", "compatible", "Am")),
            ["Alpha 100%", "Beta", "Gamma"].map(String::from)
        );
        // 11A is F#m; 12A, 10A, 11B are neighbours: none present except itself.
        assert_eq!(
            one(&mut lib, s, rule("key", "compatible", "11A")),
            ["delta"]
        );
    }

    #[test]
    fn date_ops() {
        let (mut lib, s) = library();
        assert_eq!(
            one(&mut lib, s, rule("date_added", "in_last_days", "7")),
            ["Alpha 100%"]
        );
        assert_eq!(
            one(&mut lib, s, rule("date_added", "in_last_days", "60")).len(),
            2
        );
        assert_eq!(
            one(&mut lib, s, rule("date_added", "before", "2020-01-01")),
            ["Beta"]
        );
        assert_eq!(
            one(&mut lib, s, rule("date_added", "after", "2020-01-01")).len(),
            2
        );
    }

    #[test]
    fn playlist_and_tag_rules() {
        let (mut lib, s) = library();
        let pl: i64 = lib
            .conn
            .query_row("SELECT id FROM playlists WHERE name = 'Set'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            one(&mut lib, s, rule("in_playlist", "in", &pl.to_string())),
            ["Alpha 100%", "Beta"].map(String::from)
        );
        assert_eq!(
            one(&mut lib, s, rule("in_playlist", "not_in", &pl.to_string())).len(),
            3
        );

        let tag = lib.create_tag("Peak").unwrap();
        let alpha: i64 = lib
            .conn
            .query_row("SELECT id FROM tracks WHERE title = 'Beta'", [], |r| {
                r.get(0)
            })
            .unwrap();
        lib.set_tags(&[alpha], &[tag.id], &[]).unwrap();
        let id = tag.id.to_string();
        assert_eq!(one(&mut lib, s, rule("tag", "has", &id)), ["Beta"]);
        assert_eq!(one(&mut lib, s, rule("tag", "not_has", &id)).len(), 4);
        // Renaming doesn't break the rule.
        lib.rename_tag(tag.id, "Peak time").unwrap();
        assert_eq!(one(&mut lib, s, rule("tag", "has", &id)), ["Beta"]);
    }

    #[test]
    fn tag_rule_follows_song_across_libraries() {
        let (mut lib, s1) = library();
        let parsed = ParsedLibrary {
            tracks: vec![(
                "0".into(),
                Track {
                    title: "Beta copy".into(),
                    location: "/M/B.mp3".into(),
                    ..Track::default()
                },
            )],
            ..ParsedLibrary::default()
        };
        let s2 = lib
            .import(SourceKind::RekordboxXml, "/x/o.xml", "o", &parsed, None)
            .unwrap()
            .source
            .id;
        let tag = lib.create_tag("Peak").unwrap();
        let beta: i64 = lib
            .conn
            .query_row("SELECT id FROM tracks WHERE title = 'Beta'", [], |r| {
                r.get(0)
            })
            .unwrap();
        lib.set_tags(&[beta], &[tag.id], &[]).unwrap();
        let r = rule("tag", "has", &tag.id.to_string());
        assert_eq!(one(&mut lib, s1, r.clone()), ["Beta"]);
        assert_eq!(one(&mut lib, s2, r), ["Beta copy"]);
    }

    #[test]
    fn and_or_and_empty() {
        let (mut lib, s) = library();
        let rules = vec![rule("artist", "is", "zed"), rule("rating", "gte", "5")];
        assert_eq!(titles(&mut lib, s, true, rules.clone()), ["Alpha 100%"]);
        assert_eq!(titles(&mut lib, s, false, rules).len(), 2);
        assert_eq!(titles(&mut lib, s, true, vec![]).len(), 5);
        assert_eq!(lib.count_smart_matches(s, true, &[]).unwrap(), 5);
        assert_eq!(
            lib.count_smart_matches(s, false, &[rule("year", "is", "2020")])
                .unwrap(),
            2
        );
    }

    #[test]
    fn smart_id_applies_search_and_restricts_to_source() {
        let (mut lib, s) = library();
        let sp = lib
            .create_smart_playlist(s, "Zed", true, &[rule("artist", "is", "zed")])
            .unwrap();
        let page = lib
            .query_tracks(&TrackQuery {
                smart_id: Some(sp.id),
                search: "delta".into(),
                sort: SortColumn::Position,
                limit: 10,
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(page.total, 1);
        let missing = lib.query_tracks(&TrackQuery {
            smart_id: Some(9999),
            limit: 10,
            ..TrackQuery::default()
        });
        assert!(missing.is_err());
    }

    #[test]
    fn bad_input_is_refused() {
        let (mut lib, s) = library();
        for (f, o, v) in [
            ("bpm", "gte", "fast"),
            ("bpm", "contains", "1"),
            ("rating", "is", "6"),
            ("rating", "is", "x"),
            ("year", "is", "20x0"),
            ("title", "contains", "  "),
            ("title", "gte", "a"),
            ("nope", "is", "a"),
            ("key", "is", ""),
            ("key", "compatible", "zzz"),
            ("date_added", "before", "yesterday"),
            ("date_added", "before", "2020-13-01"),
            ("date_added", "in_last_days", "-3"),
            ("tag", "has", "999"),
            ("tag", "has", "abc"),
            ("in_playlist", "in", "999"),
        ] {
            let e = lib.create_smart_playlist(s, "x", true, &[rule(f, o, v)]);
            assert!(matches!(e, Err(Error::Invalid(_))), "{f} {o} {v}");
        }
        assert!(lib.create_smart_playlist(s, "  ", true, &[]).is_err());
        assert_eq!(
            number("BPM", "x").unwrap_err().to_string(),
            "BPM needs a number"
        );
    }

    #[test]
    fn listing_gives_counts_and_field_values() {
        let (mut lib, s) = library();
        let sp = lib.create_smart_playlist(s, "all", true, &[]).unwrap();
        assert!(sp.count > 0);
        let listed = lib.smart_playlists(Some(s)).unwrap();
        assert_eq!(listed[0].count, sp.count);
        let genres = lib.smart_field_values(s, "genre").unwrap();
        assert!(genres.iter().all(|g| !g.is_empty()));
        assert!(lib.smart_field_values(s, "bpm").is_err());
    }

    #[test]
    fn crud_and_source_removal() {
        let (mut lib, s) = library();
        let a = lib
            .create_smart_playlist(s, " House  ", true, &[rule("genre", "is", "house")])
            .unwrap();
        let b = lib.create_smart_playlist(s, "All", false, &[]).unwrap();
        assert_eq!(a.name, "House");
        assert!(b.position > a.position);
        assert_eq!(lib.smart_playlists(Some(s)).unwrap().len(), 2);
        assert_eq!(lib.smart_playlists(None).unwrap()[0].id, a.id);
        let a2 = lib
            .update_smart_playlist(a.id, "Techno", false, &[rule("genre", "is", "techno")])
            .unwrap();
        assert_eq!((a2.name.as_str(), a2.match_all), ("Techno", false));
        assert!(lib.update_smart_playlist(999, "x", true, &[]).is_err());
        lib.delete_smart_playlist(b.id).unwrap();
        assert_eq!(lib.smart_playlists(Some(s)).unwrap().len(), 1);
        lib.remove_source(s).unwrap();
        assert!(lib.smart_playlists(None).unwrap().is_empty());
    }
}
