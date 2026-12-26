//! Strict URL parsing, canonicalization, and allowlist validation for TikTok & YouTube.

use std::collections::HashSet;
use url::{Host, Url};

use crate::types::{InvalidLink, LinkKind, ParsedInput, Platform, ValidatedLink};

/// Default maximum links accepted per parse call when not overridden.
pub const DEFAULT_MAX_LINKS: usize = 25;

/// Default maximum allowed URL length to prevent abuse.
pub const MAX_URL_LENGTH: usize = 2048;

const YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtube-nocookie.com",
    "www.youtube-nocookie.com",
    "youtu.be",
];

const INVIDIOUS_DEFAULT_HOSTS: &[&str] = &["youtube.kouskous.stream", "vid.kouskous.stream"];

const TIKTOK_HOSTS: &[&str] = &[
    "tiktok.com",
    "www.tiktok.com",
    "m.tiktok.com",
    "vm.tiktok.com",
    "vt.tiktok.com",
];

/// Split raw text from the Link Area on newlines and commas, trim, validate, and deduplicate.
#[must_use]
pub fn parse_links(input: &str) -> ParsedInput {
    let mut valid = Vec::new();
    let mut invalid = Vec::new();
    let mut seen = HashSet::new();
    let mut duplicate_count = 0usize;
    let mut youtube_video_count = 0usize;
    let mut youtube_playlist_count = 0usize;
    let mut tiktok_count = 0usize;

    let mut token_count = 0usize;
    for raw_token in input.split(|c| c == '\n' || c == '\r' || c == ',') {
        let token = raw_token.trim();
        if token.is_empty() {
            continue;
        }
        token_count += 1;
        if token_count > 200 {
            invalid.push(InvalidLink {
                raw: "…".to_owned(),
                reason: "Too many entries submitted (maximum 200 tokens parsed).".to_owned(),
            });
            break;
        }
        match validate_single_url(token) {
            Ok(link) => {
                if !seen.insert(link.canonical_url.clone()) {
                    duplicate_count += 1;
                    continue;
                }
                match (link.platform, link.kind) {
                    (Platform::YouTube, LinkKind::Playlist) => youtube_playlist_count += 1,
                    (Platform::YouTube, LinkKind::Video) => youtube_video_count += 1,
                    (Platform::TikTok, _) => tiktok_count += 1,
                }
                valid.push(link);
            }
            Err(reason) => invalid.push(InvalidLink {
                raw: truncate_display(token, 120),
                reason,
            }),
        }
    }

    ParsedInput {
        valid,
        invalid,
        duplicate_count,
        youtube_video_count,
        youtube_playlist_count,
        tiktok_count,
    }
}

/// Validate and canonicalize a single URL against the strict platform allowlist.
pub fn validate_single_url(raw: &str) -> Result<ValidatedLink, String> {
    if raw.len() > MAX_URL_LENGTH {
        return Err("URL is too long".to_owned());
    }
    if raw.chars().any(char::is_control) {
        return Err("URL contains invalid control characters".to_owned());
    }

    let parsed = Url::parse(raw).map_err(|_| "Not a valid URL (include https://)".to_owned())?;

    match parsed.scheme() {
        "http" | "https" => {}
        _ => return Err("Only http and https URLs are supported".to_owned()),
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URLs containing credentials are not allowed".to_owned());
    }

    let host_str = match parsed.host() {
        Some(Host::Domain(domain)) => domain.to_ascii_lowercase(),
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => {
            return Err("Direct IP addresses are not allowed".to_owned());
        }
        None => return Err("URL is missing a hostname".to_owned()),
    };

    if let Some(port) = parsed.port() {
        if port != 80 && port != 443 {
            return Err("Non-standard ports are not allowed".to_owned());
        }
    }

    if YOUTUBE_HOSTS.contains(&host_str.as_str())
        || INVIDIOUS_DEFAULT_HOSTS.contains(&host_str.as_str())
    {
        return parse_youtube_url(raw, &host_str, &parsed);
    }

    if TIKTOK_HOSTS.contains(&host_str.as_str()) {
        return parse_tiktok_url(raw, &host_str, &parsed);
    }

    Err(format!(
        "Unsupported domain '{host_str}' (only YouTube and TikTok links are accepted)"
    ))
}

fn parse_youtube_url(raw: &str, host: &str, parsed: &Url) -> Result<ValidatedLink, String> {
    let path = parsed.path().trim_end_matches('/');

    // Short link: youtu.be/<video_id> (optionally with ?list=...)
    if host == "youtu.be" {
        let video_id = path.trim_start_matches('/').split('/').next().unwrap_or("");
        if !is_valid_youtube_video_id(video_id) {
            return Err("Invalid youtu.be video link".to_owned());
        }
        let query_list = query_param(parsed, "list").filter(|id| is_valid_youtube_playlist_id(id));
        return Ok(ValidatedLink {
            raw: raw.to_owned(),
            canonical_url: format!("https://www.youtube.com/watch?v={video_id}"),
            platform: Platform::YouTube,
            kind: LinkKind::Video,
            id_hint: Some(video_id.to_owned()),
            playlist_id: query_list,
        });
    }

    let query_v = query_param(parsed, "v");
    let query_list = query_param(parsed, "list").filter(|id| is_valid_youtube_playlist_id(id));

    // Explicit playlist page: /playlist?list=...
    if path == "/playlist" {
        let list_id = query_list
            .ok_or_else(|| "YouTube playlist URL is missing a valid list ID".to_owned())?;
        return Ok(ValidatedLink {
            raw: raw.to_owned(),
            canonical_url: format!("https://www.youtube.com/playlist?list={list_id}"),
            platform: Platform::YouTube,
            kind: LinkKind::Playlist,
            id_hint: Some(list_id.clone()),
            playlist_id: Some(list_id),
        });
    }

    // Standard watch URL: /watch?v=... (preserves optional `list=` playlist_id so UI can prompt).
    if path == "/watch" {
        if let Some(video_id) = query_v {
            if !is_valid_youtube_video_id(&video_id) {
                return Err("Invalid YouTube video ID".to_owned());
            }
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.youtube.com/watch?v={video_id}"),
                platform: Platform::YouTube,
                kind: LinkKind::Video,
                id_hint: Some(video_id),
                playlist_id: query_list,
            });
        }
        if let Some(list_id) = query_list {
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.youtube.com/playlist?list={list_id}"),
                platform: Platform::YouTube,
                kind: LinkKind::Playlist,
                id_hint: Some(list_id.clone()),
                playlist_id: Some(list_id),
            });
        }
        return Err("YouTube watch URL is missing a video or playlist ID".to_owned());
    }

    // /shorts/<id>, /embed/<id>, /live/<id>, /v/<id>
    for prefix in ["/shorts/", "/embed/", "/live/", "/v/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let video_id = rest.split('/').next().unwrap_or("");
            if !is_valid_youtube_video_id(video_id) {
                return Err("Invalid YouTube video ID".to_owned());
            }
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.youtube.com/watch?v={video_id}"),
                platform: Platform::YouTube,
                kind: LinkKind::Video,
                id_hint: Some(video_id.to_owned()),
                playlist_id: query_list,
            });
        }
    }

    Err("Unrecognized YouTube URL format (use a video, Short, or playlist link)".to_owned())
}

fn parse_tiktok_url(raw: &str, host: &str, parsed: &Url) -> Result<ValidatedLink, String> {
    let path = parsed.path().trim_end_matches('/');
    if path.is_empty() || path == "/" {
        return Err("TikTok link is missing a video path".to_owned());
    }

    // Short redirect links: vm.tiktok.com/<code>, vt.tiktok.com/<code>, tiktok.com/t/<code>
    if host == "vm.tiktok.com" || host == "vt.tiktok.com" {
        let code = path.trim_start_matches('/').split('/').next().unwrap_or("");
        if !is_valid_short_code(code) {
            return Err("Invalid TikTok short link code".to_owned());
        }
        return Ok(ValidatedLink {
            raw: raw.to_owned(),
            canonical_url: format!("https://{host}/{code}"),
            platform: Platform::TikTok,
            kind: LinkKind::Video,
            id_hint: Some(code.to_owned()),
            playlist_id: None,
        });
    }

    if let Some(code) = path.strip_prefix("/t/") {
        let code = code.split('/').next().unwrap_or("");
        if !is_valid_short_code(code) {
            return Err("Invalid TikTok short link code".to_owned());
        }
        return Ok(ValidatedLink {
            raw: raw.to_owned(),
            canonical_url: format!("https://www.tiktok.com/t/{code}"),
            platform: Platform::TikTok,
            kind: LinkKind::Video,
            id_hint: Some(code.to_owned()),
            playlist_id: None,
        });
    }

    // Standard video URL: /@<user>/video/<numeric_id>
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 3
        && is_valid_tiktok_user(segments[0])
        && (segments[1] == "video" || segments[1] == "photo")
        && is_numeric_id(segments[2])
    {
        let user = segments[0];
        let kind_seg = segments[1];
        let id = segments[2];
        return Ok(ValidatedLink {
            raw: raw.to_owned(),
            canonical_url: format!("https://www.tiktok.com/{user}/{kind_seg}/{id}"),
            platform: Platform::TikTok,
            kind: LinkKind::Video,
            id_hint: Some(id.to_owned()),
            playlist_id: None,
        });
    }

    // Mobile/embed/legacy format: /v/<id>.html or /embed/v2/<id>
    if let Some(rest) = path.strip_prefix("/v/") {
        let id = rest.strip_suffix(".html").unwrap_or(rest);
        if is_numeric_id(id) {
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.tiktok.com/video/{id}"),
                platform: Platform::TikTok,
                kind: LinkKind::Video,
                id_hint: Some(id.to_owned()),
                playlist_id: None,
            });
        }
    }

    if let Some(rest) = path.strip_prefix("/video/") {
        let id = rest.split('/').next().unwrap_or("");
        if is_numeric_id(id) {
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.tiktok.com/video/{id}"),
                platform: Platform::TikTok,
                kind: LinkKind::Video,
                id_hint: Some(id.to_owned()),
                playlist_id: None,
            });
        }
    }

    if let Some(rest) = path.strip_prefix("/embed/v2/") {
        let id = rest.split('/').next().unwrap_or("");
        if is_numeric_id(id) {
            return Ok(ValidatedLink {
                raw: raw.to_owned(),
                canonical_url: format!("https://www.tiktok.com/video/{id}"),
                platform: Platform::TikTok,
                kind: LinkKind::Video,
                id_hint: Some(id.to_owned()),
                playlist_id: None,
            });
        }
    }

    Err("Unrecognized TikTok URL format (use a video or short share link)".to_owned())
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn is_valid_youtube_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_valid_youtube_playlist_id(id: &str) -> bool {
    (2..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_valid_short_code(code: &str) -> bool {
    (4..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_numeric_id(id: &str) -> bool {
    (6..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_digit())
}

fn is_valid_tiktok_user(segment: &str) -> bool {
    let Some(handle) = segment.strip_prefix('@') else {
        return false;
    };
    !handle.is_empty()
        && handle.len() <= 64
        && !handle.contains("..")
        && handle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// Validate a standalone YouTube video ID (`[A-Za-z0-9_-]{11}`).
#[must_use]
pub fn is_valid_yt_id(id: &str) -> bool {
    is_valid_youtube_video_id(id)
}

fn truncate_display(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_youtube_video_variants_and_deduplicates() {
        let input = "\
            https://www.youtube.com/watch?v=jNQXAC9IVRw\n\
            https://youtu.be/jNQXAC9IVRw?t=5,\
            https://m.youtube.com/watch?v=jNQXAC9IVRw&feature=share\n\
            https://youtube.kouskous.stream/watch?v=jNQXAC9IVRw\n\
            https://www.youtube.com/shorts/dQw4w9WgXcQ\n";
        let res = parse_links(input);
        assert_eq!(res.valid.len(), 2);
        assert_eq!(res.duplicate_count, 3);
        assert_eq!(res.youtube_video_count, 2);
        assert_eq!(res.invalid.len(), 0);
        assert_eq!(
            res.valid[0].canonical_url,
            "https://www.youtube.com/watch?v=jNQXAC9IVRw"
        );
        assert_eq!(
            res.valid[1].canonical_url,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
    }

    #[test]
    fn parses_youtube_playlist() {
        let res = parse_links("https://www.youtube.com/playlist?list=PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf");
        assert_eq!(res.valid.len(), 1);
        assert_eq!(res.youtube_playlist_count, 1);
        assert_eq!(res.valid[0].kind, LinkKind::Playlist);
        assert_eq!(
            res.valid[0].playlist_id.as_deref(),
            Some("PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf")
        );
    }

    #[test]
    fn preserves_playlist_id_on_watch_url() {
        let res = parse_links(
            "https://www.youtube.com/watch?v=_grVlDDGSHg&list=PL2F9DD46F3DBE6176&index=1",
        );
        assert_eq!(res.valid.len(), 1);
        assert_eq!(res.valid[0].kind, LinkKind::Video);
        assert_eq!(
            res.valid[0].playlist_id.as_deref(),
            Some("PL2F9DD46F3DBE6176")
        );
        assert_eq!(
            res.valid[0].canonical_url,
            "https://www.youtube.com/watch?v=_grVlDDGSHg"
        );
    }

    #[test]
    fn parses_tiktok_variants() {
        let input = "\
            https://www.tiktok.com/@scout2015/video/6718335390845095173,\
            https://vm.tiktok.com/ZM8abcdef/\n\
            https://vt.tiktok.com/ZS9xyz123/\n\
            https://www.tiktok.com/t/ZP8abcdef/";
        let res = parse_links(input);
        assert_eq!(res.valid.len(), 4);
        assert_eq!(res.tiktok_count, 4);
        assert!(res.invalid.is_empty());
    }

    #[test]
    fn rejects_unsupported_domains_ips_and_credentials() {
        let input = "\
            https://example.com/video\n\
            http://127.0.0.1/watch?v=jNQXAC9IVRw\n\
            http://user:pass@www.youtube.com/watch?v=jNQXAC9IVRw\n\
            javascript:alert(1)\n\
            https://www.youtube.com:8443/watch?v=jNQXAC9IVRw\n\
            not-a-url";
        let res = parse_links(input);
        assert!(res.valid.is_empty());
        assert_eq!(res.invalid.len(), 6);
    }
}
