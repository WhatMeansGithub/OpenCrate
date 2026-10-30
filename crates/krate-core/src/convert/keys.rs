//! Musical key notation → Engine DJ's key index.
//!
//! Sources write keys many ways: "Am", "A#m", "Abmin", "Gbmaj", "C",
//! Camelot ("8A") or Open Key ("1m"). Engine stores an index 0-23 around
//! the circle of fifths: even = major (C, G, D, ...), odd = minor (Am, Em, ...).

/// A key in Camelot notation ("8A" for A minor), as the remote library shows
/// keys to players; `None` if the key isn't recognised.
pub fn camelot(key: &str) -> Option<String> {
    let index = engine_key_index(key)?;
    let number = (index / 2 + 7) % 12 + 1;
    Some(format!(
        "{number}{}",
        if index % 2 == 1 { 'A' } else { 'B' }
    ))
}

/// Engine key index for a key string, or `None` if unrecognised.
pub fn engine_key_index(key: &str) -> Option<i32> {
    let k = key.trim();
    if k.is_empty() {
        return None;
    }
    // Camelot: 1-12 + A (minor) / B (major); 8B = C major.
    if let Some((n, minor)) = numbered(k, 'A', 'B') {
        return Some(2 * (n - 8).rem_euclid(12) + i32::from(minor));
    }
    // Open Key: 1-12 + m (minor) / d (major); 1d = C major.
    if let Some((n, minor)) = numbered(k, 'm', 'd') {
        return Some(2 * (n - 1).rem_euclid(12) + i32::from(minor));
    }

    let mut chars = k.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let mut pitch: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut rest: String = chars.collect();
    if rest.starts_with('#') || rest.starts_with('♯') {
        pitch += 1;
        rest = rest.chars().skip(1).collect();
    } else if rest.starts_with('b') || rest.starts_with('♭') {
        // A "b" right after the note letter is a flat: "Bbm", "Gbmaj".
        pitch -= 1;
        rest = rest.chars().skip(1).collect();
    }
    let rest = rest.trim().to_ascii_lowercase();
    let minor = match rest.as_str() {
        "" | "maj" | "major" | "dur" => false,
        "m" | "min" | "minor" | "moll" => true,
        _ => return None,
    };
    let pitch = pitch.rem_euclid(12);
    Some(if minor {
        // Use the relative major's position, +1 for minor.
        2 * ((pitch + 3) * 7).rem_euclid(12) + 1
    } else {
        2 * (pitch * 7).rem_euclid(12)
    })
}

/// "8A" → (8, true) with `minor_suffix` = 'A'.
fn numbered(k: &str, minor_suffix: char, major_suffix: char) -> Option<(i32, bool)> {
    let last = k.chars().last()?;
    let digits = &k[..k.len() - last.len_utf8()];
    let n: i32 = digits.parse().ok().filter(|n| (1..=12).contains(n))?;
    if last == minor_suffix {
        Some((n, true))
    } else if last == major_suffix {
        Some((n, false))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names() {
        for (key, idx) in [
            ("C", 0),
            ("Am", 1),
            ("G", 2),
            ("Cm", 19),
            ("Cmin", 19),
            ("F#m", 7),
            ("Gbmin", 7),
            ("Dbm", 9),
            ("C#m", 9),
            ("Bbm", 15),
            ("Bmaj", 10),
            ("Gbmaj", 12),
            ("Abmaj", 16),
            ("Dm", 23),
        ] {
            assert_eq!(engine_key_index(key), Some(idx), "{key}");
        }
    }

    #[test]
    fn camelot_and_open_key() {
        assert_eq!(engine_key_index("8B"), Some(0));
        assert_eq!(engine_key_index("8A"), Some(1));
        assert_eq!(engine_key_index("5A"), Some(19)); // Cm
        assert_eq!(engine_key_index("1d"), Some(0));
        assert_eq!(engine_key_index("1m"), Some(1));
        assert_eq!(engine_key_index("7A"), Some(23)); // Dm
        assert_eq!(engine_key_index("06A"), Some(21)); // Gm, zero-padded
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(engine_key_index(""), None);
        assert_eq!(engine_key_index("H"), None);
        assert_eq!(engine_key_index("13A"), None);
    }

    #[test]
    fn camelot_names() {
        assert_eq!(camelot("Am").as_deref(), Some("8A"));
        assert_eq!(camelot("C").as_deref(), Some("8B"));
        assert_eq!(camelot("11A").as_deref(), Some("11A"));
        assert_eq!(camelot("F#m").as_deref(), Some("11A"));
        assert_eq!(camelot("nonsense"), None);
    }
}
