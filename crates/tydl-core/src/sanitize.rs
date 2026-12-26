//! Safe, readable, collision-free filename sanitization for MP4 and ZIP outputs.

use std::collections::HashSet;

const MAX_STEM_CHARS: usize = 96;
const MAX_STEM_BYTES: usize = 160;
const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitize an arbitrary video title into a safe `<stem>.mp4` filename.
#[must_use]
pub fn sanitize_mp4_filename(title: &str, fallback_id: &str) -> String {
    let stem = sanitize_stem(title, fallback_id);
    format!("{stem}.mp4")
}

/// Sanitize an arbitrary filename stem, stripping path separators, control chars,
/// reserved device names, and leading/trailing dots or spaces.
#[must_use]
pub fn sanitize_stem(title: &str, fallback_id: &str) -> String {
    let mut cleaned = String::with_capacity(title.len().min(MAX_STEM_CHARS));
    let mut last_was_space = false;

    let mut byte_len = 0usize;
    let mut char_len = 0usize;

    for ch in title.chars() {
        let is_bidi = matches!(
            ch,
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        );
        if is_bidi {
            continue;
        }
        let is_bad = matches!(
            ch,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
        ) || ch.is_control();

        let mapped = if is_bad { ' ' } else { ch };
        if mapped.is_whitespace() {
            if !last_was_space && !cleaned.is_empty() {
                if byte_len + 1 > MAX_STEM_BYTES || char_len + 1 > MAX_STEM_CHARS {
                    break;
                }
                cleaned.push(' ');
                byte_len += 1;
                char_len += 1;
                last_was_space = true;
            }
        } else {
            let ch_bytes = mapped.len_utf8();
            if byte_len + ch_bytes > MAX_STEM_BYTES || char_len + 1 > MAX_STEM_CHARS {
                break;
            }
            cleaned.push(mapped);
            byte_len += ch_bytes;
            char_len += 1;
            last_was_space = false;
        }
    }

    let no_dots = cleaned.replace("..", " ");
    let collapsed = no_dots.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim().trim_matches('.').trim();
    let stem = if trimmed.is_empty() {
        let safe_fallback = sanitize_fallback_id(fallback_id);
        if safe_fallback.is_empty() {
            "video".to_owned()
        } else {
            format!("video-{safe_fallback}")
        }
    } else {
        trimmed.to_owned()
    };

    let upper = stem.to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&upper.as_str()) {
        format!("{stem}_video")
    } else {
        stem
    }
}

/// Produce a collision-free MP4 filename given an already-used set of lowercase names.
pub fn unique_mp4_filename(title: &str, fallback_id: &str, used_lower: &mut HashSet<String>) -> String {
    let base_stem = sanitize_stem(title, fallback_id);
    let candidate = format!("{base_stem}.mp4");
    if used_lower.insert(candidate.to_ascii_lowercase()) {
        return candidate;
    }

    for index in 2..10_000 {
        let numbered = format!("{base_stem} ({index}).mp4");
        if used_lower.insert(numbered.to_ascii_lowercase()) {
            return numbered;
        }
    }

    let safe_id = sanitize_fallback_id(fallback_id);
    let fallback = if safe_id.is_empty() {
        format!("video-{}.mp4", used_lower.len() + 1)
    } else {
        format!("video-{safe_id}-{}.mp4", used_lower.len() + 1)
    };
    used_lower.insert(fallback.to_ascii_lowercase());
    fallback
}

fn sanitize_fallback_id(fallback_id: &str) -> String {
    fallback_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect()
}

/// Strip non-ASCII characters strictly for legacy HTTP `Content-Disposition` `filename=` header.
#[must_use]
pub fn ascii_header_filename(name: &str) -> String {
    let out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_path_traversal_and_illegal_chars() {
        assert_eq!(
            sanitize_mp4_filename("../../etc/passwd:bad*name?", "abc"),
            "etc passwd bad name.mp4"
        );
    }

    #[test]
    fn handles_empty_and_reserved_names() {
        assert_eq!(sanitize_mp4_filename("   ...", "xyz123"), "video-xyz123.mp4");
        assert_eq!(sanitize_mp4_filename("CON", "1"), "CON_video.mp4");
    }

    #[test]
    fn deduplicates_case_insensitively() {
        let mut used = HashSet::new();
        assert_eq!(unique_mp4_filename("Demo Clip", "1", &mut used), "Demo Clip.mp4");
        assert_eq!(unique_mp4_filename("demo clip", "2", &mut used), "demo clip (2).mp4");
        assert_eq!(unique_mp4_filename("Demo Clip", "3", &mut used), "Demo Clip (3).mp4");
    }
}
