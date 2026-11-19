//! Deciding which files a "convert everything" scan may convert: pure
//! rules on top of `audio::ffmpeg`, so they can be tested without files.
//! Nothing here reads or writes the disk.

use std::collections::HashMap;

use crate::audio::ffmpeg::{self, Format, Source};

/// What the scan decided about one file.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Can be converted to the target under the no-upconvert rules.
    Candidate {
        source_format: Option<Format>,
        source_bitrate_kbps: Option<u32>,
        target_bitrate_kbps: Option<u32>,
    },
    /// Already in the target format; nothing to do.
    AlreadyTarget,
    /// Can't or shouldn't be converted; the text says why.
    Refused(String),
    Missing,
}

/// Judge one file. `exists` is whether the file is on disk; `probe` is
/// the result of reading it (an error message if it couldn't be read).
pub fn classify(exists: bool, probe: Result<Source, String>, target: Format) -> Verdict {
    if !exists {
        return Verdict::Missing;
    }
    let source = match probe {
        Ok(s) => s,
        Err(e) => return Verdict::Refused(format!("can't read the file: {e}")),
    };
    if source.format == Some(target) {
        return Verdict::AlreadyTarget;
    }
    match ffmpeg::check(&source, target) {
        Ok(plan) => Verdict::Candidate {
            source_format: source.format,
            source_bitrate_kbps: source.bitrate_kbps,
            target_bitrate_kbps: plan.bitrate_kbps,
        },
        Err(e) => Verdict::Refused(e.to_string()),
    }
}

/// Make a reason the same for every file: "(192 kbit/s)" and "(256
/// kbit/s)" become "(N kbit/s)", so they group together.
fn normalize(reason: &str) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut chars = reason.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            let mut digits = String::from(c);
            while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                digits.push(*d);
                chars.next();
            }
            // Keep numbers that aren't bit rates (e.g. "(2)").
            let rest: String = chars.clone().take(7).collect();
            if rest.starts_with(" kbit/s") {
                out.push('N');
            } else {
                out.push_str(&digits);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Count refusals by reason (numbers normalised), most common first.
pub fn group_reasons(reasons: &[String]) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for r in reasons {
        *counts.entry(normalize(r)).or_default() += 1;
    }
    let mut v: Vec<_> = counts.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(format: Format, lossless: bool, kbps: Option<u32>) -> Source {
        Source {
            format: Some(format),
            lossless,
            bitrate_kbps: kbps,
            bit_depth: lossless.then_some(16),
        }
    }

    #[test]
    fn missing_and_unreadable() {
        assert_eq!(
            classify(false, Ok(src(Format::Flac, true, None)), Format::Aiff),
            Verdict::Missing
        );
        assert!(matches!(
            classify(true, Err("bad".into()), Format::Aiff),
            Verdict::Refused(r) if r.contains("bad")
        ));
    }

    #[test]
    fn same_format_is_not_a_candidate() {
        assert_eq!(
            classify(true, Ok(src(Format::Aiff, true, None)), Format::Aiff),
            Verdict::AlreadyTarget
        );
    }

    #[test]
    fn lossless_converts_lossy_to_lossless_refused() {
        assert!(matches!(
            classify(true, Ok(src(Format::Flac, true, None)), Format::Aiff),
            Verdict::Candidate { .. }
        ));
        assert!(matches!(
            classify(true, Ok(src(Format::Mp3, false, Some(320))), Format::Aiff),
            Verdict::Refused(_)
        ));
    }

    #[test]
    fn lossy_to_lower_lossy_is_candidate() {
        let v = classify(true, Ok(src(Format::Mp3, false, Some(320))), Format::Aac);
        assert_eq!(
            v,
            Verdict::Candidate {
                source_format: Some(Format::Mp3),
                source_bitrate_kbps: Some(320),
                target_bitrate_kbps: Some(256),
            }
        );
    }

    #[test]
    fn reasons_group_across_bit_rates() {
        let r = vec![
            "this file is lossy (192 kbit/s); x".to_string(),
            "this file is lossy (320 kbit/s); x".to_string(),
            "other".to_string(),
        ];
        let g = group_reasons(&r);
        assert_eq!(g[0], ("this file is lossy (N kbit/s); x".to_string(), 2));
        assert_eq!(g[1], ("other".to_string(), 1));
    }
}
