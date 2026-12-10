//! A Traktor `collection.nml` as text plus the position of every element.
//!
//! The writer never re-serialises the file: it finds the byte ranges it wants
//! to change and splices new text in ([`Edits`]). Everything it doesn't touch
//! (header, AUDIO_ID, smart lists, attribute order, escaping, line breaks)
//! is therefore copied byte for byte, and no edits at all give back exactly
//! the input.
//!
//! `quick-xml` finds the element boundaries; attribute values inside a start
//! tag are located here, so one value can be replaced without rewriting the
//! rest of the tag.

use std::ops::Range;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::{Error, Result};

/// One element and where it sits in the source text.
#[derive(Debug)]
pub(crate) struct Element {
    name: Range<usize>,
    /// The start tag, `<...>` or `<.../>`.
    pub tag: Range<usize>,
    /// Where `</name>` starts (the end of the tag for `<.../>`).
    pub close: usize,
    /// Just after the element.
    pub end: usize,
    pub self_closing: bool,
    pub children: Vec<Element>,
}

impl Element {
    pub fn name<'a>(&self, src: &'a str) -> &'a str {
        &src[self.name.clone()]
    }

    pub fn child(&self, src: &str, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name(src) == name)
    }

    pub fn children_named<'a, 's>(
        &'a self,
        src: &'s str,
        name: &'s str,
    ) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.name(src) == name)
    }

    /// An attribute's value, unescaped.
    pub fn attr(&self, src: &str, name: &str) -> Option<String> {
        let tag = &src[self.tag.clone()];
        let (_, value) = attributes(tag)
            .into_iter()
            .find(|(n, _)| &tag[n.clone()] == name)?;
        let raw = tag[value].replace(['\n', '\r', '\t'], " ");
        Some(match quick_xml::escape::unescape(&raw) {
            Ok(text) => text.into_owned(),
            Err(_) => raw,
        })
    }

    pub fn attr_f64(&self, src: &str, name: &str) -> Option<f64> {
        self.attr(src, name)?.parse().ok()
    }

    /// The start tag with these attributes set (values given unescaped):
    /// existing ones keep their place, new ones go at the end, and the rest
    /// of the tag is untouched.
    pub fn tag_with(&self, src: &str, changes: &[(&str, String)]) -> String {
        let mut tag = src[self.tag.clone()].to_string();
        for (name, value) in changes {
            let found = attributes(&tag)
                .into_iter()
                .find(|(n, _)| &tag[n.clone()] == *name);
            match found {
                Some((_, range)) => tag.replace_range(range, &escape(value)),
                None => {
                    let end = if tag.ends_with("/>") {
                        tag.len() - 2
                    } else {
                        tag.len() - 1
                    };
                    tag.insert_str(end, &format!(" {name}=\"{}\"", escape(value)));
                }
            }
        }
        tag
    }
}

/// `(name, value)` ranges of the attributes in a start tag.
fn attributes(tag: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let bytes = tag.as_bytes();
    let space = |b: u8| b.is_ascii_whitespace();
    let mut out = Vec::new();
    // Past "<Name".
    let mut i = 1;
    while i < bytes.len() && !space(bytes[i]) && !matches!(bytes[i], b'>' | b'/') {
        i += 1;
    }
    loop {
        while i < bytes.len() && space(bytes[i]) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !space(bytes[i]) && !matches!(bytes[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = start..i;
        while i < bytes.len() && space(bytes[i]) {
            i += 1;
        }
        if name.is_empty() || bytes.get(i) != Some(&b'=') {
            return out;
        }
        i += 1;
        while i < bytes.len() && space(bytes[i]) {
            i += 1;
        }
        let Some(&quote @ (b'"' | b'\'')) = bytes.get(i) else {
            return out;
        };
        i += 1;
        let value_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        out.push((name, value_start..i));
        i += 1;
    }
}

/// Escape an attribute value the way Traktor does (`&`, `<`, `"`; `>` and
/// `'` stay). Line breaks are written as references so they survive reading;
/// characters XML can't hold are dropped.
pub(crate) fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Where the line holding `end` goes on: `end`, plus a following line break.
pub(crate) fn with_newline(src: &str, end: usize) -> usize {
    let rest = &src[end..];
    if rest.starts_with("\r\n") {
        end + 2
    } else if rest.starts_with('\n') {
        end + 1
    } else {
        end
    }
}

/// Read the element tree of `src`; returns the `NML` element.
pub(crate) fn parse(src: &str) -> Result<Element> {
    let broken = || Error::Unsupported("the Traktor collection isn't complete XML".into());
    let mut reader = Reader::from_str(src);
    let mut open: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        let finished = match event {
            Event::Start(_) => {
                open.push(element(src, start..end, false)?);
                None
            }
            Event::Empty(_) => Some(element(src, start..end, true)?),
            Event::End(_) => {
                let mut done = open.pop().ok_or_else(broken)?;
                done.close = start;
                done.end = end;
                Some(done)
            }
            Event::Eof => break,
            _ => None,
        };
        if let Some(done) = finished {
            match open.last_mut() {
                Some(parent) => parent.children.push(done),
                None => root = Some(done),
            }
        }
    }
    match root {
        Some(r) if open.is_empty() && r.name(src) == "NML" => Ok(r),
        _ => Err(broken()),
    }
}

fn element(src: &str, tag: Range<usize>, self_closing: bool) -> Result<Element> {
    let text = src
        .get(tag.clone())
        .filter(|t| t.starts_with('<') && t.ends_with('>'))
        .ok_or_else(|| Error::Unsupported("the Traktor collection couldn't be indexed".into()))?;
    let name_len = text[1..]
        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
        .unwrap_or(text.len() - 1);
    Ok(Element {
        name: tag.start + 1..tag.start + 1 + name_len,
        close: tag.end,
        end: tag.end,
        tag,
        self_closing,
        children: Vec::new(),
    })
}

/// Changes to a source text: replacements of byte ranges (an empty range is
/// an insertion). Insertions at the same place keep the order they were made.
#[derive(Debug, Default)]
pub(crate) struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    pub fn replace(&mut self, range: Range<usize>, text: String) {
        self.0.push((range, text));
    }

    pub fn insert(&mut self, at: usize, text: String) {
        self.replace(at..at, text);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Take over another set of changes, after the ones already here.
    pub fn append(&mut self, other: Edits) {
        self.0.extend(other.0);
    }

    pub fn apply(mut self, src: &str) -> Result<String> {
        // A stable sort; an insertion goes before a replacement that starts
        // at the same place.
        self.0.sort_by_key(|(r, _)| (r.start, r.end));
        let mut out = String::with_capacity(src.len());
        let mut done = 0;
        for (range, text) in self.0 {
            let kept = src
                .get(done..range.start)
                .ok_or_else(|| Error::Unsupported("overlapping changes; nothing written".into()))?;
            out.push_str(kept);
            out.push_str(&text);
            done = range.end;
        }
        out.push_str(src.get(done..).unwrap_or_default());
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"20\"><A X=\"1 &amp; 2\" Y='a>b'><B></B>\n</A>\n<C/></NML>\n";

    #[test]
    fn finds_elements_and_attributes() {
        let root = parse(SRC).unwrap();
        assert_eq!(root.children.len(), 2);
        let a = root.child(SRC, "A").unwrap();
        assert_eq!(a.attr(SRC, "X").as_deref(), Some("1 & 2"));
        assert_eq!(a.attr(SRC, "Y").as_deref(), Some("a>b"));
        assert_eq!(&SRC[a.close..a.end], "</A>");
        assert!(root.child(SRC, "C").unwrap().self_closing);
    }

    #[test]
    fn edits_only_touch_their_ranges() {
        assert_eq!(Edits::default().apply(SRC).unwrap(), SRC);
        let root = parse(SRC).unwrap();
        let a = root.child(SRC, "A").unwrap();
        let mut edits = Edits::default();
        edits.replace(
            a.tag.clone(),
            a.tag_with(SRC, &[("X", "<\"".into()), ("Z", "new".into())]),
        );
        edits.insert(a.close, "<D></D>".into());
        let out = edits.apply(SRC).unwrap();
        assert_eq!(
            out,
            SRC.replace(
                "X=\"1 &amp; 2\" Y='a>b'",
                "X=\"&lt;&quot;\" Y='a>b' Z=\"new\""
            )
            .replace("</A>", "<D></D></A>")
        );
    }

    #[test]
    fn rejects_cut_off_files() {
        assert!(parse("<NML><COLLECTION>").is_err());
        assert!(parse("<DJ_PLAYLISTS></DJ_PLAYLISTS>").is_err());
    }
}
