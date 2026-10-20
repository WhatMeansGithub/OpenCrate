//! Text fixes used by Smart Fixes. Each takes a string and returns the
//! corrected string; returning the input unchanged means "nothing to fix".
//! They're deliberately conservative: a fix that's wrong for a real title
//! (e.g. stripping "5" from "5 Minutes Late") is worse than no fix.

use std::sync::LazyLock;

use regex::Regex;

/// `LazyLock` compiles each regex once, the first time it's used.
macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("valid regex"));
    };
}

/// Collapse runs of whitespace, trim, and drop separators left dangling at
/// either end (" - ", "|", ":") after something was removed.
pub fn tidy(s: &str) -> String {
    re!(SPACES, r"\s+");
    re!(EDGES, r"^[\s\-–—|:,]+|[\s\-–—|:,]+$");
    re!(EMPTY_BRACKETS, r"\(\s*\)|\[\s*\]|\{\s*\}");
    re!(SPACE_BEFORE_CLOSE, r"\s+([)\]}])");
    re!(SPACE_AFTER_OPEN, r"([(\[{])\s+");
    let s = EMPTY_BRACKETS.replace_all(s, "");
    let s = SPACES.replace_all(&s, " ");
    let s = SPACE_BEFORE_CLOSE.replace_all(&s, "$1");
    let s = SPACE_AFTER_OPEN.replace_all(&s, "$1");
    EDGES.replace_all(&s, "").into_owned()
}

/// Remove invisible characters: control characters, zero-width spaces and
/// left/right-to-left marks (one was found in real file names on a USB
/// stick), and the byte-order mark.
pub fn strip_invisible(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !(c.is_control() && *c != '\t')
                && !matches!(
                    *c,
                    '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'
                )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Casing
// ---------------------------------------------------------------------------

/// True if `s` has at least 4 letters and all of them are upper case, or all
/// lower case.
pub fn is_single_case(s: &str) -> bool {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 4
        && (letters.iter().all(|c| c.is_uppercase()) || letters.iter().all(|c| c.is_lowercase()))
}

/// Title case for all-caps / all-lowercase text: capitalise words, keep small
/// words lower case mid-title, and keep DJ shorthands in their usual form.
pub fn title_case(s: &str) -> String {
    const SMALL: &[&str] = &[
        "a", "an", "and", "as", "at", "but", "by", "for", "in", "of", "or", "the", "to", "vs",
        "vs.", "x", "feat.", "ft.", "feat", "ft", "with", "de", "del", "da", "di", "du", "des",
        "la", "le", "y", "et", "und", "von", "van",
    ];
    const KEEP_UPPER: &[&str] = &[
        "dj", "mc", "uk", "us", "usa", "ep", "lp", "vip", "ii", "iii", "iv", "vi", "vii", "viii",
        "ix", "xi", "xii", "ny", "nyc", "la", "ufo", "edm", "tv", "ok",
    ];
    let mut out = String::with_capacity(s.len());
    let mut first_word = true;
    for (i, token) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let lower = token.to_lowercase();
        // Strip surrounding brackets/punctuation for the word lists.
        let core: String = lower
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '.')
            .to_string();
        let after_bracket = token.starts_with('(') || token.starts_with('[');
        let word = if KEEP_UPPER.contains(&core.as_str()) && core != "la" {
            lower.to_uppercase()
        } else if !first_word && !after_bracket && SMALL.contains(&core.as_str()) {
            lower
        } else {
            capitalise(&lower)
        };
        out.push_str(&word);
        if !token.is_empty() {
            first_word = false;
        }
    }
    out
}

/// Upper-case the first letter (after any leading brackets/quotes), and the
/// letter after a hyphen or apostrophe-free word boundary like "o'".
fn capitalise(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut capitalise_next = true;
    for c in word.chars() {
        if capitalise_next && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            capitalise_next = false;
        } else {
            out.push(c);
            if c == '-' || c == '/' {
                capitalise_next = true;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Encoded characters and garbage
// ---------------------------------------------------------------------------

/// Decode HTML entities like `&amp;`, `&quot;`, `&#39;` and `&#x27;`.
pub fn decode_entities(s: &str) -> String {
    re!(
        ENTITY,
        r"&(#[0-9]{1,6}|#[xX][0-9a-fA-F]{1,6}|[a-zA-Z]{2,8});"
    );
    ENTITY
        .replace_all(s, |caps: &regex::Captures| {
            let name = &caps[1];
            let decoded =
                if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                } else {
                    match name {
                        "amp" => Some("&".into()),
                        "quot" => Some("\"".into()),
                        "apos" => Some("'".into()),
                        "lt" => Some("<".into()),
                        "gt" => Some(">".into()),
                        "nbsp" => Some(" ".into()),
                        "ndash" => Some("–".into()),
                        "mdash" => Some("—".into()),
                        "rsquo" | "lsquo" => Some("'".into()),
                        _ => None,
                    }
                };
            decoded.unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned()
}

/// Repair "mojibake": UTF-8 text that was decoded as Windows-1252/Latin-1,
/// e.g. "CafÃ©" → "Café", including double encodings like "ÃƒÂ¼" → "ü".
/// Also removes invisible characters. Text that isn't mojibake is returned
/// unchanged.
pub fn fix_garbage(s: &str) -> String {
    let mut current = strip_invisible(s);
    for _ in 0..3 {
        match undo_mojibake(&current) {
            Some(fixed) if fixed != current => current = fixed,
            _ => break,
        }
    }
    current
}

fn undo_mojibake(s: &str) -> Option<String> {
    // Only attempt it when the telltale lead characters are present.
    if !s
        .chars()
        .any(|c| matches!(c, 'Ã' | 'Â' | 'â' | 'Ð' | 'Ñ' | 'Å' | 'Ä'))
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(s.len());
    for c in s.chars() {
        bytes.push(cp1252_byte(c)?);
    }
    let decoded = String::from_utf8(bytes).ok()?;
    // Accept only if it actually reduced the number of suspicious characters.
    let suspicious = |t: &str| {
        t.chars()
            .filter(|c| matches!(c, 'Ã' | 'Â' | 'â' | 'Ð' | 'Å' | 'Ä'))
            .count()
    };
    (suspicious(&decoded) < suspicious(s)).then_some(decoded)
}

/// The Windows-1252 byte for a character, if it has one.
fn cp1252_byte(c: char) -> Option<u8> {
    let code = c as u32;
    if code < 0x80 || (0xA0..=0xFF).contains(&code) {
        return Some(code as u8);
    }
    const HIGH: [(char, u8); 27] = [
        ('€', 0x80),
        ('‚', 0x82),
        ('ƒ', 0x83),
        ('„', 0x84),
        ('…', 0x85),
        ('†', 0x86),
        ('‡', 0x87),
        ('ˆ', 0x88),
        ('‰', 0x89),
        ('Š', 0x8A),
        ('‹', 0x8B),
        ('Œ', 0x8C),
        ('Ž', 0x8E),
        ('‘', 0x91),
        ('’', 0x92),
        ('“', 0x93),
        ('”', 0x94),
        ('•', 0x95),
        ('–', 0x96),
        ('—', 0x97),
        ('˜', 0x98),
        ('™', 0x99),
        ('š', 0x9A),
        ('›', 0x9B),
        ('œ', 0x9C),
        ('ž', 0x9E),
        ('Ÿ', 0x9F),
    ];
    HIGH.iter()
        .find(|(ch, _)| *ch == c)
        .map(|(_, b)| *b)
        // Undefined cp1252 slots survive as C1 control characters.
        .or_else(|| (0x80..=0x9F).contains(&code).then_some(code as u8))
}

// ---------------------------------------------------------------------------
// Promotional text, URLs, number prefixes
// ---------------------------------------------------------------------------

/// Remove promotional text: bracketed groups mentioning it ("[Free Download]",
/// "(OUT NOW)"), and the bare phrases.
pub fn remove_promo(s: &str) -> String {
    re!(
        BRACKETED,
        r"(?i)[\(\[\{][^\)\]\}]*\b(free\s*(download|dl)|out\s*now|available\s*now|buy\s*(now|link)|pre[\s-]?order|exclusive|promo(tional)?(\s*only)?|released|preview|clip|snippet|free)\b[^\)\]\}]*[\)\]\}]"
    );
    re!(
        BARE,
        r"(?i)\s*[-|:]?\s*\b(free\s*(download|dl)|out\s*now|available\s*now|buy\s*now|pre[\s-]?order\s*now)\b!*"
    );
    if !BRACKETED.is_match(s) && !BARE.is_match(s) {
        return s.to_string();
    }
    let s = BRACKETED.replace_all(s, "");
    tidy(&BARE.replace_all(&s, ""))
}

// URLs, bare domains ("www.electronicfresh.com", "label.bandcamp.com") and
// e-mail addresses. URLs stop at whitespace, brackets and quotes, so
// "<https://www.freac.org/>" doesn't swallow its closing ">".
re!(
    URL,
    r#"(?i)\b(https?://[^\s()\[\]<>"]+|www\.[^\s()\[\]<>"]+|[\w.+-]+@[\w-]+\.[\w.]+|[\w-]+(\.[\w-]+)*\.(com|net|org|de|nl|co\.uk|uk|io|fm|me|info|biz|ru|fr|es|it|be|ch|at|pl|xyz|club|music|audio|dj)\b(/[^\s()\[\]<>"]*)?)"#
);

/// Whether `s` contains a URL, domain or e-mail address.
pub fn has_url(s: &str) -> bool {
    URL.is_match(s)
}

/// Remove URLs, bare domains and e-mail addresses, plus what they leave
/// behind: empty brackets ("<>", "()") and lead-ins like "Visit".
pub fn remove_urls(s: &str) -> String {
    re!(EMPTY_BRACKETS, r"[(\[<{]\s*[)\]>}]");
    re!(
        LEFTOVER,
        r"(?i)^\s*(visit|see|via|at|from|purchased( at| from)?|bought( at| from)?|downloaded( at| from)?|get it( at| on)?|buy( at| on)?|available( at| on)?|more( at)?|info)?\s*[:\-|]?\s*$"
    );
    if !URL.is_match(s) {
        return s.to_string();
    }
    let s = URL.replace_all(s, "");
    let s = tidy(&EMPTY_BRACKETS.replace_all(&s, ""));
    // "Visit https://..." would leave just "Visit".
    if LEFTOVER.is_match(&s) {
        String::new()
    } else {
        s
    }
}

/// Remove a leading track number. Conservative, because many real titles
/// start with numbers ("5 Minutes Late", "2 Clicks"): only removes
/// "01 - ", "1. ", "1-03 " (disc-track), a zero-padded "01 ", or a bare
/// number that equals the track's track-number tag.
pub fn remove_number_prefix(s: &str, track_number: Option<u32>) -> String {
    re!(SEPARATED, r"^\d{1,3}\s*[-–.)_]\s+(\S)");
    re!(DISC_TRACK, r"^\d{1,2}-\d{1,3}\s+(\S)");
    re!(ZERO_PADDED, r"^0\d{1,2}\s+(\S)");
    re!(BARE, r"^(\d{1,3})\s+(\S)");
    for pattern in [&*SEPARATED, &*DISC_TRACK, &*ZERO_PADDED] {
        if pattern.is_match(s) {
            return tidy(&pattern.replace(s, "$1"));
        }
    }
    if let (Some(caps), Some(n)) = (BARE.captures(s), track_number)
        && caps[1].parse::<u32>().ok() == Some(n)
    {
        return tidy(&BARE.replace(s, "$2"));
    }
    s.to_string()
}

/// Replace the given characters with spaces (default "_"), then tidy.
pub fn replace_with_space(s: &str, chars: &[char]) -> String {
    if !s.chars().any(|c| chars.contains(&c)) {
        return s.to_string();
    }
    tidy(
        &s.chars()
            .map(|c| if chars.contains(&c) { ' ' } else { c })
            .collect::<String>(),
    )
}

// ---------------------------------------------------------------------------
// Mix names, remixers, artists
// ---------------------------------------------------------------------------

const MIX_WORDS: &str = r"(?:remix|rmx|mix|edit|re-?edit|dub|rework|re-?work|bootleg|version|vip|instrumental|refix|flip)";

/// "Track - Original Mix" / "Track Original Mix" → "Track (Original Mix)".
pub fn add_mix_parentheses(s: &str) -> String {
    if s.trim_end().ends_with(')') || s.trim_end().ends_with(']') {
        return s.to_string();
    }
    static DASHED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?i)^(.+?)\s+[-–]\s+([^-–]*\b{MIX_WORDS})\s*$")).expect("valid regex")
    });
    static COMMON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(.+?)\s+((original|extended|club|radio|dub|instrumental|vocal)\s+(mix|edit|version))\s*$").expect("valid regex")
    });
    for pattern in [&*DASHED, &*COMMON] {
        if let Some(c) = pattern.captures(s) {
            return format!("{} ({})", c[1].trim(), c[2].trim());
        }
    }
    s.to_string()
}

/// The remixer named in a title like "Track (Someone Remix)", if any.
/// Generic mixes ("Original Mix", "Extended Mix", "Radio Edit", ...) don't
/// name a remixer.
pub fn remixer_from_title(title: &str) -> Option<String> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)[\(\[]\s*([^\(\)\[\]]+?)\s+(?:'s\s+)?{MIX_WORDS}\s*[\)\]]"
        ))
        .expect("valid regex")
    });
    const GENERIC: &[&str] = &[
        "original",
        "extended",
        "club",
        "radio",
        "dub",
        "instrumental",
        "vocal",
        "short",
        "long",
        "album",
        "single",
        "main",
        "clean",
        "dirty",
        "acapella",
        "a cappella",
        "mixed",
        "continuous",
        "12\"",
        "7\"",
        "12 inch",
        "7 inch",
        "re",
        "the",
        "vip",
        "deep",
        "special",
        "alternative",
        "alt",
        "full",
        "live",
        "studio",
        "bonus",
        "unreleased",
        "demo",
        "rough",
        "final",
        "master",
        "new",
    ];
    for caps in GROUP.captures_iter(title) {
        let who = caps[1].trim();
        let who = who
            .strip_suffix("'s")
            .or_else(|| who.strip_suffix("’s"))
            .unwrap_or(who)
            .trim();
        // "(Fish Go Deep Vocal Mix)" names "Fish Go Deep", not "... Vocal".
        const DESCRIPTIVE: &[&str] = &[
            "vocal",
            "dub",
            "extended",
            "club",
            "original",
            "instrumental",
            "radio",
        ];
        let mut words: Vec<&str> = who.split_whitespace().collect();
        while words.len() > 1
            && words
                .last()
                .is_some_and(|w| DESCRIPTIVE.contains(&w.to_lowercase().as_str()))
        {
            words.pop();
        }
        let who = words.join(" ");
        if who.is_empty() || GENERIC.contains(&who.to_lowercase().as_str()) {
            continue;
        }
        return Some(who);
    }
    None
}

/// Split "Artist - Title" (or "Artist_-_Title") into its parts, for tracks
/// that have no artist. Leading track numbers are dropped first.
pub fn split_artist_title(title: &str) -> Option<(String, String)> {
    let cleaned = remove_number_prefix(&title.replace("_-_", " - "), None);
    let (artist, rest) = cleaned
        .split_once(" - ")
        .or_else(|| cleaned.split_once(" – "))?;
    let (artist, rest) = (tidy(artist), tidy(rest));
    // Reject obvious non-artists: numbers or very long "artists".
    if artist.is_empty()
        || rest.is_empty()
        || artist.chars().all(|c| c.is_ascii_digit())
        || artist.len() > 80
    {
        return None;
    }
    Some((artist, rest))
}

/// The title without a leading "Artist - " that repeats the track's
/// artist ("Cristina Lazic - Jumpin'" with artist "Cristina Lazic"), as
/// store downloads often have.
pub fn remove_repeated_artist(title: &str, artist: &str) -> Option<String> {
    let (found, rest) = split_artist_title(title)?;
    (!artist.trim().is_empty() && found.to_lowercase() == tidy(artist).to_lowercase())
        .then_some(rest)
}

/// Words that end label names but are often left out of title suffixes
/// ("Bamboleo" for the label "Bamboleo Records").
const LABEL_WORDS: &[&str] = &["records", "recordings", "music", "digital", "label", "recs"];

fn label_core(name: &str) -> String {
    let mut words: Vec<String> = tidy(name)
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    while words.len() > 1
        && words
            .last()
            .is_some_and(|w| LABEL_WORDS.contains(&w.as_str()))
    {
        words.pop();
    }
    words.join(" ")
}

/// The title without a store-style " - Label" suffix, when the suffix is
/// the track's label or the label part of an album like "Cabeza Ep -
/// Bamboleo Records". "Jumpin' (Original Mix) - Bamboleo" → "Jumpin'
/// (Original Mix)".
pub fn remove_label_suffix(title: &str, label: &str, album: &str) -> Option<String> {
    let (rest, suffix) = title
        .rsplit_once(" - ")
        .or_else(|| title.rsplit_once(" – "))?;
    let rest = tidy(rest);
    if rest.is_empty() {
        return None;
    }
    let album_label = album
        .rsplit_once(" - ")
        .or_else(|| album.rsplit_once(" – "))
        .map(|(_, l)| l);
    let suffix = label_core(suffix);
    [Some(label), album_label]
        .into_iter()
        .flatten()
        .filter(|l| !l.trim().is_empty())
        .any(|l| label_core(l) == suffix)
        .then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_a_repeated_artist() {
        assert_eq!(
            remove_repeated_artist("Cristina Lazic - Jumpin' (Original Mix)", "Cristina Lazic")
                .as_deref(),
            Some("Jumpin' (Original Mix)")
        );
        assert_eq!(
            remove_repeated_artist("Someone Else - Jumpin'", "Cristina Lazic"),
            None
        );
        assert_eq!(
            remove_repeated_artist("Jumpin' - Original Mix", "Cristina Lazic"),
            None
        );
    }

    #[test]
    fn removes_a_label_suffix() {
        let t = "Jumpin' (Original Mix) - Bamboleo";
        assert_eq!(
            remove_label_suffix(t, "", "Cabeza Ep - Bamboleo Records").as_deref(),
            Some("Jumpin' (Original Mix)")
        );
        assert_eq!(
            remove_label_suffix(t, "Bamboleo Records", "").as_deref(),
            Some("Jumpin' (Original Mix)")
        );
        assert_eq!(
            remove_label_suffix(t, "Bamboleo", "").as_deref(),
            Some("Jumpin' (Original Mix)")
        );
        // Not the label: a mix name or anything else stays.
        assert_eq!(
            remove_label_suffix("Jumpin' - Original Mix", "Bamboleo", ""),
            None
        );
        assert_eq!(remove_label_suffix(t, "Other Records", "Cabeza Ep"), None);
        // "Records" alone isn't a label match for every label.
        assert_eq!(
            remove_label_suffix("Track - Records", "Bamboleo Records", ""),
            None
        );
    }

    #[test]
    fn tidies_spacing_and_leftovers() {
        assert_eq!(tidy("  Track   Name  - "), "Track Name");
        assert_eq!(tidy("Track ( )"), "Track");
        assert_eq!(tidy("Track ( Dub )"), "Track (Dub)");
    }

    #[test]
    fn casing() {
        assert!(is_single_case("LOSE CONTROL"));
        assert!(!is_single_case("Lose Control"));
        assert!(!is_single_case("UK")); // too short to judge
        assert_eq!(title_case("DJ HEARTSTRING"), "DJ Heartstring");
        assert_eq!(
            title_case("the last hour of the night"),
            "The Last Hour of the Night"
        );
        assert_eq!(
            title_case("LIGHTS OUT (LEMON8 LIGHTS ON MIX)"),
            "Lights Out (Lemon8 Lights On Mix)"
        );
        assert_eq!(
            title_case("one night in north glasgow"),
            "One Night in North Glasgow"
        );
    }

    #[test]
    fn entities_and_garbage() {
        assert_eq!(
            decode_entities("Rock &amp; Roll &#39;99&#x21;"),
            "Rock & Roll '99!"
        );
        assert_eq!(decode_entities("AT&T"), "AT&T");
        assert_eq!(fix_garbage("CafÃ© del Mar"), "Café del Mar");
        assert_eq!(fix_garbage("MÃƒÂ¼ller"), "Müller");
        assert_eq!(fix_garbage("Café del Mar"), "Café del Mar");
        assert_eq!(
            fix_garbage("Saeed & Palash \u{200e}– Watching"),
            "Saeed & Palash – Watching"
        );
        // Legit text with Ã stays.
        assert_eq!(fix_garbage("SÃO PAULO"), "SÃO PAULO");
    }

    #[test]
    fn promo_and_urls() {
        assert_eq!(remove_promo("Eazy Says [Free Download]"), "Eazy Says");
        assert_eq!(
            remove_promo("Track (OUT NOW!) (Original Mix)"),
            "Track (Original Mix)"
        );
        assert_eq!(remove_promo("Track - Free DL"), "Track");
        assert_eq!(remove_promo("Exclusive Love"), "Exclusive Love");
        assert_eq!(remove_urls("www.electronicfresh.com"), "");
        assert_eq!(
            remove_urls("Track (visit https://x.com/a)"),
            "Track (visit)"
        );
        assert_eq!(remove_urls("Lost Tide | label.bandcamp.com"), "Lost Tide");
        assert_eq!(remove_urls("Mr. Fingers"), "Mr. Fingers");
        assert_eq!(remove_urls("Visit https://lobstertheremin.com"), "");
        assert_eq!(remove_urls("https://heydj.pro/"), "");
        assert_eq!(
            remove_urls("fre:ac - free audio converter <https://www.freac.org/>"),
            "fre:ac - free audio converter"
        );
        assert!(has_url("www.mediahuman.com"));
        assert!(!has_url("Saw Recordings – SAW009"));
        assert_eq!(
            remove_promo("When You Groove  (Original Mix)"),
            "When You Groove  (Original Mix)"
        );
    }

    #[test]
    fn number_prefixes_are_conservative() {
        assert_eq!(
            remove_number_prefix("01 - House Check", None),
            "House Check"
        );
        assert_eq!(remove_number_prefix("1-03 Manuscript", None), "Manuscript");
        assert_eq!(remove_number_prefix("04 Prism", None), "Prism");
        assert_eq!(remove_number_prefix("9 Tando", Some(9)), "Tando");
        // Real titles that start with numbers stay.
        assert_eq!(
            remove_number_prefix("5 Minutes Late (Original Mix)", None),
            "5 Minutes Late (Original Mix)"
        );
        assert_eq!(remove_number_prefix("2 Clicks", Some(7)), "2 Clicks");
        assert_eq!(remove_number_prefix("404badpathway", None), "404badpathway");
    }

    #[test]
    fn mix_names_and_remixers() {
        assert_eq!(
            add_mix_parentheses("Lose Control - Original Mix"),
            "Lose Control (Original Mix)"
        );
        assert_eq!(
            add_mix_parentheses("Lose Control Extended Mix"),
            "Lose Control (Extended Mix)"
        );
        assert_eq!(
            add_mix_parentheses("Lose Control (Original Mix)"),
            "Lose Control (Original Mix)"
        );
        assert_eq!(add_mix_parentheses("Mix It Up"), "Mix It Up");
        assert_eq!(
            remixer_from_title("Mogli (Zisko Remix)").as_deref(),
            Some("Zisko")
        );
        assert_eq!(
            remixer_from_title("Lights Out (Lemon8 Lights On Mix)").as_deref(),
            Some("Lemon8 Lights On")
        );
        assert_eq!(remixer_from_title("Track (Original Mix)"), None);
        assert_eq!(
            remixer_from_title("Track [Robag Wruhme's Remix]").as_deref(),
            Some("Robag Wruhme")
        );
        assert_eq!(
            remixer_from_title("Track (Fish Go Deep Vocal Mix)").as_deref(),
            Some("Fish Go Deep")
        );
    }

    #[test]
    fn artist_title_split() {
        assert_eq!(
            split_artist_title("Caniche - Moaning Slow"),
            Some(("Caniche".into(), "Moaning Slow".into()))
        );
        assert_eq!(
            split_artist_title("Artist_-_Title"),
            Some(("Artist".into(), "Title".into()))
        );
        assert_eq!(
            split_artist_title("01 - Loudeast - Lights Off!"),
            Some(("Loudeast".into(), "Lights Off!".into()))
        );
        assert_eq!(split_artist_title("No separator here"), None);
    }

    #[test]
    fn replace_chars() {
        assert_eq!(
            replace_with_space("Ket_Robinson_Body_Spell", &['_']),
            "Ket Robinson Body Spell"
        );
    }
}
