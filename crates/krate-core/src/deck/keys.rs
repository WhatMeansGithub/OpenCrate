//! Musical keys for key sync: read the notations DJ apps use ("Am", "F#m",
//! "Dbm", Camelot "8A", Open Key "1m"), shift them, and find the smallest
//! shift that makes one key fit another (same key or its relative
//! major/minor - the same Camelot number).
//!
//! `convert::keys` also reads keys, for writing them to Engine DJ, but
//! accepts other spellings ("06A", "moll"); this one matches what the decks
//! show (`src/lib/features/player/keys.ts`), so key sync acts on exactly the
//! keys that are on screen.

use super::grid::round_half_up;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// 0 = C, 1 = C#/Db, ... 11 = B.
    pub pitch: i32,
    pub minor: bool,
}

/// Camelot number (1-12) of a key: C major = 8B, A minor = 8A.
pub fn camelot(k: Key) -> i32 {
    let major = if k.minor {
        (k.pitch + 3).rem_euclid(12)
    } else {
        k.pitch
    };
    (7 * major + 7).rem_euclid(12) + 1
}

/// The key with Camelot number `n` (1-12).
fn from_camelot(n: i32, minor: bool) -> Key {
    // Inverse of camelot(): 7 is its own inverse mod 12.
    let major = (7 * (n - 8)).rem_euclid(12);
    let pitch = if minor {
        (major - 3).rem_euclid(12)
    } else {
        major
    };
    Key { pitch, minor }
}

/// "8A" → (8, "A"): a number 1-12 without a leading zero, then the rest.
fn numbered(t: &str) -> Option<(i32, &str)> {
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, rest) = t.split_at(digits);
    if number.starts_with('0') {
        return None;
    }
    let n: i32 = number.parse().ok().filter(|n| (1..=12).contains(n))?;
    Some((n, rest.trim_start()))
}

pub fn parse_key(text: &str) -> Option<Key> {
    let t = text.trim();
    if let Some((n, letter)) = numbered(t) {
        return match letter.to_ascii_lowercase().as_str() {
            "a" => Some(from_camelot(n, true)),
            "b" => Some(from_camelot(n, false)),
            // Open Key: 1d = C major, 1m = A minor; Open Key n = Camelot n + 7.
            "m" => Some(from_camelot((n + 6).rem_euclid(12) + 1, true)),
            "d" => Some(from_camelot((n + 6).rem_euclid(12) + 1, false)),
            _ => None,
        };
    }
    let mut chars = t.chars();
    let mut pitch = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str().trim_start();
    let rest = if let Some(r) = rest.strip_prefix(['#', '♯']) {
        pitch += 1;
        r
    } else if let Some(r) = rest.strip_prefix(['b', 'B', '♭']) {
        pitch -= 1;
        r
    } else {
        rest
    };
    let minor = match rest.trim_start().to_ascii_lowercase().as_str() {
        "m" | "min" | "minor" => true,
        "" | "maj" | "major" => false,
        _ => return None,
    };
    Some(Key {
        pitch: i32::rem_euclid(pitch, 12),
        minor,
    })
}

pub fn shift_key(k: Key, semitones: f64) -> Key {
    Key {
        pitch: (k.pitch + round_half_up(semitones) as i32).rem_euclid(12),
        ..k
    }
}

/// Smallest shift (-6..6 semitones) that puts `key` on `target`'s Camelot
/// number: the same key, or its relative major/minor.
pub fn key_sync_shift(key: Key, target: Key) -> f64 {
    let want = camelot(target);
    [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6]
        .into_iter()
        .map(f64::from)
        .find(|s| camelot(shift_key(key, *s)) == want)
        .unwrap_or(0.0)
}

/// Pitch change in semitones from playing at `speed` without keylock.
pub fn speed_semitones(speed: f64) -> f64 {
    12.0 * speed.log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Key {
        parse_key(text).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn notations_agree() {
        for same in [
            ["Am", "8A", "1m", "a minor", "Amin"],
            ["C", "8B", "1d", "Cmaj", "c major"],
            ["F#m", "11A", "4 m", "Gbm", "F♯m"],
        ] {
            for text in same {
                assert_eq!(key(text), key(same[0]), "{text}");
            }
        }
        assert_eq!(key("Bb"), key("A#"));
        for bad in ["", "H", "13A", "06A", "0A", "Cx", "8"] {
            assert_eq!(parse_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn camelot_numbers() {
        assert_eq!((camelot(key("Am")), camelot(key("C"))), (8, 8));
        assert_eq!((camelot(key("Em")), camelot(key("F#m"))), (9, 11));
    }

    #[test]
    fn smallest_shift_to_the_masters_key() {
        // Same Camelot number already (relative major): nothing to do.
        assert_eq!(key_sync_shift(key("C"), key("Am")), 0.0);
        // Am → Bm is two up; Am → Gm two down.
        assert_eq!(key_sync_shift(key("Am"), key("Bm")), 2.0);
        assert_eq!(key_sync_shift(key("Am"), key("Gm")), -2.0);
        assert_eq!(speed_semitones(2.0), 12.0);
    }
}
