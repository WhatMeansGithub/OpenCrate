//! File paths relative to a computer's music folder, safe to take from a
//! snapshot someone else wrote.
//!
//! This works on strings, not `std::path`, so Windows paths are handled (and
//! tested) the same on any computer.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::{Error, Result};

/// The path rules of the computer a path is turned into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStyle {
    Mac,
    Windows,
}

impl PathStyle {
    pub fn current() -> Self {
        if cfg!(windows) {
            PathStyle::Windows
        } else {
            PathStyle::Mac
        }
    }
}

/// A path below the music folder: `/` separators, Unicode NFC, never empty,
/// never `.` or `..`, never absolute.
///
/// The field is private, so every value has passed [`RelativePath::new`];
/// `try_from` makes reading a snapshot go through the same check.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelativePath(String);

impl TryFrom<String> for RelativePath {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        RelativePath::new(&text)
    }
}

impl From<RelativePath> for String {
    fn from(path: RelativePath) -> String {
        path.0
    }
}

/// Names Windows keeps for devices, whatever the extension.
fn reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| ('1'..='9').contains(&c)))
}

/// Whether Windows can hold a file or folder of this name.
fn windows_name(part: &str) -> bool {
    !part.contains(['<', '>', ':', '"', '|', '?', '*', '\\'])
        && !part.ends_with(['.', ' '])
        && !reserved(part)
}

/// Components of an absolute or relative path of the given style.
fn components(path: &str, style: PathStyle) -> Vec<String> {
    // On macOS a backslash is an ordinary character in a name.
    let path = match style {
        PathStyle::Windows => path.replace('\\', "/"),
        PathStyle::Mac => path.to_string(),
    };
    path.nfc()
        .collect::<String>()
        .split('/')
        .map(str::to_string)
        .collect()
}

fn is_absolute(path: &str, style: PathStyle) -> bool {
    match style {
        PathStyle::Mac => path.starts_with('/'),
        PathStyle::Windows => {
            let b = path.as_bytes();
            let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':';
            (drive && matches!(b[2], b'\\' | b'/'))
                || path.starts_with("\\\\")
                || path.starts_with("//")
        }
    }
}

impl RelativePath {
    pub fn new(text: &str) -> Result<Self> {
        let path: String = text.nfc().collect();
        let usable = !path.is_empty()
            && !path.chars().any(char::is_control)
            && path
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        if usable {
            Ok(RelativePath(path))
        } else {
            Err(Error::Invalid(format!(
                "not a path inside the music folder: {text:?}"
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `file` as a path below `root` (both absolute, of this computer), or
    /// `None` if it isn't below it. Case is ignored, as the default macOS and
    /// Windows file systems do, and so is NFC/NFD spelling.
    pub fn below(root: &str, file: &str, style: PathStyle) -> Option<Self> {
        if !is_absolute(root, style) || !is_absolute(file, style) {
            return None;
        }
        let mut root = components(root, style);
        // A trailing separator ("/Music/", "C:\") leaves an empty last part.
        while root.last().is_some_and(String::is_empty) {
            root.pop();
        }
        let file = components(file, style);
        if file.len() <= root.len() {
            return None;
        }
        let (head, rest) = file.split_at(root.len());
        let same = head
            .iter()
            .zip(&root)
            .all(|(a, b)| a.to_lowercase() == b.to_lowercase());
        if !same {
            return None;
        }
        RelativePath::new(&rest.join("/")).ok()
    }

    /// The absolute path below `root` on a computer with this style's rules.
    /// Fails where that system can't hold the name.
    pub fn to_local(&self, root: &str, style: PathStyle) -> Result<String> {
        if !is_absolute(root, style) {
            return Err(Error::Invalid(format!(
                "the music folder must be a full path: {root:?}"
            )));
        }
        let separator = match style {
            PathStyle::Mac => "/",
            PathStyle::Windows => "\\",
        };
        if style == PathStyle::Windows && !self.0.split('/').all(windows_name) {
            return Err(Error::Invalid(format!(
                "Windows can't hold a file named {:?}",
                self.0
            )));
        }
        let root = match style {
            PathStyle::Windows => root.replace('/', "\\"),
            PathStyle::Mac => root.to_string(),
        };
        let root = root.trim_end_matches(separator);
        let rest = self.0.replace('/', separator);
        Ok(format!("{root}{separator}{rest}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(text: &str) -> RelativePath {
        RelativePath::new(text).unwrap()
    }

    #[test]
    fn paths_go_from_one_system_to_the_other() {
        let mac = PathStyle::Mac;
        let win = PathStyle::Windows;
        let path = RelativePath::below("/Users/me/Music/", "/Users/me/Music/House/a.mp3", mac);
        assert_eq!(path, Some(rel("House/a.mp3")));
        assert_eq!(
            rel("House/a.mp3").to_local("D:\\Tunes\\", win).unwrap(),
            "D:\\Tunes\\House\\a.mp3"
        );
        assert_eq!(
            RelativePath::below("d:/tunes", "D:\\Tunes\\House\\a.mp3", win),
            Some(rel("House/a.mp3"))
        );
        assert_eq!(
            RelativePath::below("\\\\nas\\music", "\\\\NAS\\Music\\a.mp3", win),
            Some(rel("a.mp3"))
        );
        assert_eq!(rel("a.mp3").to_local("/", mac).unwrap(), "/a.mp3");
        assert_eq!(rel("a.mp3").to_local("C:\\", win).unwrap(), "C:\\a.mp3");
    }

    #[test]
    fn nfd_and_nfc_spellings_are_the_same_file() {
        // "é" as one character and as "e" + combining accent.
        let found = RelativePath::below(
            "/Music/Caf\u{e9}",
            "/Music/Cafe\u{301}/Ame\u{301}lie.mp3",
            PathStyle::Mac,
        );
        assert_eq!(found, Some(rel("Am\u{e9}lie.mp3")));
        assert_eq!(rel("Ame\u{301}lie.mp3").as_str(), "Am\u{e9}lie.mp3");
    }

    #[test]
    fn nothing_escapes_the_music_folder() {
        for bad in [
            "",
            "/etc/passwd",
            "..",
            "../a",
            "a/../../b",
            "a//b",
            "a/./b",
            "a/",
        ] {
            assert!(RelativePath::new(bad).is_err(), "{bad:?}");
        }
        let mac = PathStyle::Mac;
        assert_eq!(RelativePath::below("/Music", "/Music2/a.mp3", mac), None);
        assert_eq!(RelativePath::below("/Music", "/Music", mac), None);
        assert_eq!(
            RelativePath::below("/Music", "/Music/../etc/passwd", mac),
            None
        );
        assert_eq!(RelativePath::below("", "/Music/a.mp3", mac), None);
        // Fine as a name on macOS; on Windows each would mean something else.
        for tricky in [
            "..\\..\\a",
            "C:/Windows/a",
            "a:stream",
            "CON.mp3",
            "x./a",
            "a?",
        ] {
            let path = rel(tricky);
            assert!(
                path.to_local("C:\\Music", PathStyle::Windows).is_err(),
                "{tricky}"
            );
            assert!(path.to_local("/Music", mac).unwrap().starts_with("/Music/"));
        }
    }
}
