//! Safe subprocess wrapper around `yt-dlp`:
//! - No shell execution (`Command::args` + `--` terminator).
//! - Hardened flags (`--ignore-config`, `--no-exec`, `--playlist-end`, `--max-filesize`).
//! - Re-validates resolved URLs against `tydl_core::validate_single_url` + public-IP check.
//! - Clean process-group termination on cancel/timeout with bounded `wait()`.
//! - Never leaks raw filesystem paths or stderr text to clients.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tydl_core::{is_valid_yt_id, validate_single_url, AudioFormat};

use crate::security::{
    ensure_file_within_dir, resolve_and_validate_direct_media_url, verify_url_resolves_public,
};

const MAX_METADATA_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_PROGRESS_LINE_BYTES: usize = 16 * 1024;
const ALLOWED_MEDIA_EXTS: &[&str] = &[
    "mkv", "mp4", "webm", "mov", "m4a", "mp3", "opus", "ogg", "oga", "flac", "aac", "weba", "mka",
    "wav", "ts", "flv", "avi",
];

/// Metadata for a single video entry resolved from a URL or playlist.
#[derive(Debug, Clone)]
pub struct ResolvedEntry {
    pub url: String,
    pub id: String,
    pub title: String,
    pub duration_seconds: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct YtDlpJson {
    id: Option<String>,
    title: Option<String>,
    webpage_url: Option<String>,
    url: Option<String>,
    duration: Option<f64>,
    entries: Option<Vec<YtDlpFlatEntry>>,
}

#[derive(Debug, Deserialize)]
struct YtDlpFlatEntry {
    id: Option<String>,
    title: Option<String>,
    url: Option<String>,
    duration: Option<f64>,
}

/// Resolve a single video URL or enumerate a playlist using `yt-dlp --flat-playlist --dump-single-json`.
pub async fn resolve_url(
    ytdlp_bin: &str,
    cache_dir: &Path,
    url: &str,
    is_playlist: bool,
    max_playlist_items: usize,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<(Vec<ResolvedEntry>, Vec<String>), String> {
    if validate_single_url(url).is_err() {
        return Err("Unsupported or invalid media URL.".to_owned());
    }
    let url_for_dns = url.to_owned();
    tokio::task::spawn_blocking(move || verify_url_resolves_public(&url_for_dns))
        .await
        .map_err(|_| "Could not validate video host.".to_owned())??;

    let mut cmd = Command::new(ytdlp_bin);
    configure_base_env(&mut cmd, cache_dir);
    cmd.args([
        "--ignore-config",
        "--no-exec",
        "--no-mark-watched",
        "--no-warnings",
        "--no-color",
        "--js-runtimes",
        "node",
        "--skip-download",
        "--dump-single-json",
    ]);

    if is_playlist {
        let playlist_end = max_playlist_items.saturating_add(1).to_string();
        cmd.args(["--flat-playlist", "--yes-playlist", "--playlist-end", &playlist_end]);
    } else {
        cmd.args(["--no-playlist"]);
    }

    cmd.arg("--").arg(url);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, "failed to spawn yt-dlp for resolve");
        "Video extractor is temporarily unavailable.".to_owned()
    })?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to read extractor output.".to_owned())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Failed to read extractor diagnostics.".to_owned())?;

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut stderr).take(256 * 1024).read_to_end(&mut buf).await;
        // Drain any remaining bytes so yt-dlp cannot block on a full stderr pipe.
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        buf
    });

    let stdout_task = tokio::spawn(async move {
        let mut out = Vec::new();
        let mut chunk = [0u8; 32 * 1024];
        loop {
            match stdout.read(&mut chunk).await {
                Ok(0) => break Ok(out),
                Ok(n) => {
                    if out.len().saturating_add(n) > MAX_METADATA_JSON_BYTES {
                        break Err("Playlist metadata exceeded maximum allowed size.".to_owned());
                    }
                    out.extend_from_slice(&chunk[..n]);
                }
                Err(_) => break Err("Failed reading extractor metadata stream.".to_owned()),
            }
        }
    });

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            terminate_child(&mut child).await;
            return Err("Cancelled".to_owned());
        }
        res = tokio::time::timeout(timeout, child.wait()) => match res {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                tracing::error!(error = %e, "yt-dlp resolve wait failed");
                return Err("Video extractor failed unexpectedly.".to_owned());
            }
            Err(_) => {
                terminate_child(&mut child).await;
                return Err("Timed out while resolving video information.".to_owned());
            }
        }
    };

    let stderr_bytes = stderr_task.await.unwrap_or_default();
    if !status.success() {
        return Err(friendly_ytdlp_error(&stderr_bytes));
    }

    let stdout_bytes = stdout_task
        .await
        .map_err(|_| "Extractor metadata task failed.".to_owned())??;

    let parsed: YtDlpJson = serde_json::from_slice(&stdout_bytes)
        .map_err(|_| "Could not parse video metadata from extractor.".to_owned())?;

    if let Some(entries) = parsed.entries {
        let mut warnings = Vec::new();
        let total = entries.len();
        let slice = if total > max_playlist_items {
            warnings.push(format!(
                "Playlist has more than {max_playlist_items} videos (the available limit). Only the first {max_playlist_items} items were queued."
            ));
            &entries[..max_playlist_items]
        } else {
            &entries[..]
        };

        let mut skipped_unavailable = false;
        let mut resolved = Vec::with_capacity(slice.len());
        for (idx, entry) in slice.iter().enumerate() {
            let entry_id = entry
                .id
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("item-{}", idx + 1));

            let candidate_url = entry
                .url
                .as_deref()
                .and_then(|u| validate_single_url(u).ok().map(|v| v.canonical_url))
                .or_else(|| {
                    is_valid_yt_id(&entry_id)
                        .then(|| format!("https://www.youtube.com/watch?v={entry_id}"))
                });

            let title = entry
                .title
                .clone()
                .filter(|t| {
                    let trimmed = t.trim();
                    !trimmed.is_empty()
                        && trimmed != "[Private video]"
                        && trimmed != "[Deleted video]"
                });

            let (Some(entry_url), Some(title)) = (candidate_url, title) else {
                skipped_unavailable = true;
                continue;
            };

            resolved.push(ResolvedEntry {
                url: entry_url,
                id: sanitize_id_hint(&entry_id),
                title,
                duration_seconds: entry.duration,
            });
        }

        if skipped_unavailable {
            warnings.push(
                "Some unavailable, private, or unsupported entries in the playlist were skipped."
                    .to_owned(),
            );
        }

        if resolved.is_empty() {
            return Err("No downloadable public videos were found in this playlist.".to_owned());
        }
        return Ok((resolved, warnings));
    }

    let id = parsed
        .id
        .map(|s| sanitize_id_hint(&s))
        .unwrap_or_else(|| "video".to_owned());
    let title = parsed
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| id.clone());
    let resolved_url = parsed
        .webpage_url
        .or(parsed.url)
        .and_then(|u| validate_single_url(&u).ok().map(|v| v.canonical_url))
        .unwrap_or_else(|| url.to_owned());

    Ok((
        vec![ResolvedEntry {
            url: resolved_url,
            id,
            title,
            duration_seconds: parsed.duration,
        }],
        Vec::new(),
    ))
}

/// Result returned by [`download_video`] indicating the downloaded file and whether
/// `yt-dlp` invoked FFmpeg internally to merge separate video/audio streams.
#[derive(Debug, Clone)]
pub struct DownloadedMedia {
    pub path: PathBuf,
    pub muxed_by_ytdlp: bool,
}

/// Download a single video to `work_dir` using `yt-dlp`, invoking `on_progress(percent)`
/// whenever yt-dlp emits a reliable percentage.
///
/// When `max_height` is `None` (`QualityPreset::Original`), prefers native H.264 + AAC MP4
/// streams at the highest available resolution so FFmpeg transcoding is avoided.
#[allow(clippy::too_many_arguments)]
pub async fn download_video<F>(
    ytdlp_bin: &str,
    ffmpeg_bin: &str,
    cache_dir: &Path,
    url: &str,
    work_dir: &Path,
    max_height: Option<u32>,
    max_filesize_bytes: u64,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DownloadedMedia, String>
where
    F: FnMut(f32) + Send,
{
    let (format_candidates, sort_spec) = match max_height {
        None => (
            vec![
                (
                    "bv*[ext=mp4][vcodec^=avc1]+ba[ext=m4a]/b[ext=mp4][vcodec^=avc1][acodec^=mp4a]/bv*[vcodec^=avc1]+ba[acodec^=mp4a]".to_owned(),
                    "mp4",
                ),
                (
                    "bv*+ba/b".to_owned(),
                    "mkv",
                ),
                (
                    "bv*[protocol^=m3u8][vcodec^=avc1]+ba[protocol^=m3u8]/bv*[protocol^=m3u8]+ba[protocol^=m3u8]/b[protocol^=m3u8]".to_owned(),
                    "mkv",
                ),
            ],
            "vcodec:h264,acodec:aac,ext:mp4:m4a,res".to_owned(),
        ),
        Some(h) => (
            vec![
                (
                    format!("bv*[ext=mp4][vcodec^=avc1][height<={h}]+ba[ext=m4a]/b[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<={h}]"),
                    "mp4",
                ),
                (
                    format!("bv*[height<={h}]+ba/b[height<={h}]/b"),
                    "mkv",
                ),
                (
                    format!("bv*[protocol^=m3u8][height<={h}]+ba[protocol^=m3u8]/bv*[protocol^=m3u8]+ba[protocol^=m3u8]/b[protocol^=m3u8]"),
                    "mkv",
                ),
            ],
            format!("vcodec:h264,acodec:aac,ext:mp4:m4a,res:{h}"),
        ),
    };
    download_with_candidates(
        ytdlp_bin,
        ffmpeg_bin,
        cache_dir,
        url,
        work_dir,
        &format_candidates,
        Some(&sort_spec),
        max_filesize_bytes,
        timeout,
        cancel,
        on_progress,
    )
    .await
}

/// Result of attempting to extract a browser-direct MP4 URL without downloading media bytes.
#[derive(Clone)]
pub struct DirectUrlResult {
    pub media_url: String,
    pub id: String,
    pub title: String,
    pub duration_seconds: Option<f64>,
    pub file_size_bytes: Option<u64>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

impl std::fmt::Debug for DirectUrlResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectUrlResult")
            .field("media_url", &"<redacted>")
            .field("id", &self.id)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct YtDlpDirectJson {
    id: Option<String>,
    title: Option<String>,
    ext: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    protocol: Option<String>,
    url: Option<String>,
    duration: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    cookies: Option<String>,
    http_headers: Option<std::collections::HashMap<String, String>>,
}

/// Attempt to extract a cookie-free, public, allowlisted single-file MP4 (`h264` + `aac`)
/// media URL directly from `yt-dlp` without transferring video bytes through the server.
///
/// Never logs the signed media URL. Returns `Err(short_reason)` so callers fall back
/// cleanly and automatically to server-side downloading.
pub async fn extract_direct_mp4_url(
    ytdlp_bin: &str,
    cache_dir: &Path,
    url: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<DirectUrlResult, String> {
    if validate_single_url(url).is_err() {
        return Err("unsupported link".to_owned());
    }
    let url_for_dns = url.to_owned();
    tokio::task::spawn_blocking(move || verify_url_resolves_public(&url_for_dns))
        .await
        .map_err(|_| "host check failed".to_owned())??;

    let mut cmd = Command::new(ytdlp_bin);
    configure_base_env(&mut cmd, cache_dir);
    cmd.args([
        "--ignore-config",
        "--no-exec",
        "--no-mark-watched",
        "--no-warnings",
        "--no-color",
        "--no-playlist",
        "--js-runtimes",
        "node",
        "--skip-download",
        "--dump-single-json",
        "-f",
        "b[ext=mp4][vcodec^=avc1][acodec^=mp4a]/b[ext=mp4][vcodec^=h264][acodec^=aac]",
        "--",
    ])
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|_| "direct extractor unavailable".to_owned())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "direct extractor output unavailable".to_owned())?;

    let stdout_task = tokio::spawn(async move {
        let mut out = Vec::new();
        let mut chunk = [0u8; 32 * 1024];
        loop {
            match stdout.read(&mut chunk).await {
                Ok(0) => break Ok(out),
                Ok(n) => {
                    if out.len().saturating_add(n) > MAX_METADATA_JSON_BYTES {
                        break Err("metadata too large".to_owned());
                    }
                    out.extend_from_slice(&chunk[..n]);
                }
                Err(_) => break Err("metadata stream error".to_owned()),
            }
        }
    });

    let extract_deadline = tokio::time::Instant::now() + timeout;
    let status = tokio::select! {
        _ = cancel.cancelled() => {
            terminate_child(&mut child).await;
            stdout_task.abort();
            return Err("Cancelled".to_owned());
        }
        res = tokio::time::timeout(timeout, child.wait()) => match res {
            Ok(Ok(s)) => s,
            Ok(Err(_)) => {
                stdout_task.abort();
                return Err("extractor error".to_owned());
            }
            Err(_) => {
                terminate_child(&mut child).await;
                stdout_task.abort();
                return Err("extraction timed out".to_owned());
            }
        }
    };

    if !status.success() {
        stdout_task.abort();
        return Err("no single-file MP4 stream available".to_owned());
    }

    let rem_stdout = extract_deadline.saturating_duration_since(tokio::time::Instant::now());
    let bytes = tokio::time::timeout(rem_stdout.max(Duration::from_secs(1)), stdout_task)
        .await
        .map_err(|_| "metadata read timed out".to_owned())?
        .map_err(|_| "metadata read failed".to_owned())??;
    let info: YtDlpDirectJson =
        serde_json::from_slice(&bytes).map_err(|_| "invalid metadata".to_owned())?;

    let proto_ok = info
        .protocol
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case("https"));
    let ext_ok = info
        .ext
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
    let v_ok = info
        .vcodec
        .as_deref()
        .is_some_and(|v| v.starts_with("avc1") || v == "h264");
    let a_ok = info
        .acodec
        .as_deref()
        .is_some_and(|a| a.starts_with("mp4a") || a == "aac");
    if !proto_ok || !ext_ok || !v_ok || !a_ok {
        return Err("stream is not standalone HTTPS H.264/AAC MP4".to_owned());
    }

    if info.cookies.as_deref().is_some_and(|c| !c.trim().is_empty()) {
        return Err("source requires session cookies".to_owned());
    }
    if let Some(hdrs) = &info.http_headers {
        let needs_auth = hdrs.keys().any(|k| {
            k.eq_ignore_ascii_case("cookie")
                || k.eq_ignore_ascii_case("authorization")
                || k.eq_ignore_ascii_case("proxy-authorization")
        });
        if needs_auth {
            return Err("source requires authenticated headers".to_owned());
        }
    }

    let media_url = info
        .url
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "no direct media URL returned".to_owned())?;

    // Strict SSRF + HTTPS + CDN allowlist validation, returning pinned public SocketAddrs
    // so reqwest cannot hit a DNS-rebinding TOCTOU during the preflight HEAD probe.
    let url_to_check = media_url.clone();
    let (parsed_url, pinned_addrs) =
        tokio::task::spawn_blocking(move || resolve_and_validate_direct_media_url(&url_to_check))
            .await
            .map_err(|_| "direct URL check failed".to_owned())??;

    let Some(host) = parsed_url.host_str() else {
        return Err("direct media URL missing host".to_owned());
    };
    let probe_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &pinned_addrs)
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|_| "probe client failed".to_owned())?;
    let probe_res = tokio::select! {
        _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
        r = probe_client.head(parsed_url.as_str()).send() => r,
    };
    match probe_res {
        Ok(resp)
            if resp.status().is_success()
                || resp.status() == reqwest::StatusCode::PARTIAL_CONTENT =>
        {
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let ct_ok = matches!(
                ct.as_str(),
                "video/mp4" | "application/octet-stream" | "binary/octet-stream"
            );
            if !ct_ok {
                return Err("CDN did not return MP4 media type".to_owned());
            }
        }
        Ok(_) => return Err("CDN blocked headerless browser access".to_owned()),
        Err(_) => return Err("CDN preflight check failed".to_owned()),
    }

    let default_exp = chrono::Utc::now() + chrono::Duration::minutes(5);
    let url_exp = parsed_url
        .query_pairs()
        .filter(|(k, _)| {
            k.eq_ignore_ascii_case("expire") || k.eq_ignore_ascii_case("x-expires")
        })
        .filter_map(|(_, v)| v.parse::<i64>().ok())
        .filter_map(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|dt| dt - chrono::Duration::seconds(30))
        .min();
    let expires_at = url_exp.map_or(default_exp, |e| e.min(default_exp));
    if expires_at <= chrono::Utc::now() + chrono::Duration::seconds(15) {
        return Err("direct media URL expired too soon".to_owned());
    }

    let id = info
        .id
        .map(|s| sanitize_id_hint(&s))
        .unwrap_or_else(|| "video".to_owned());
    let title = info
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| id.clone());

    Ok(DirectUrlResult {
        media_url: String::from(parsed_url),
        id,
        title,
        duration_seconds: info.duration,
        file_size_bytes: info.filesize.or(info.filesize_approx),
        expires_at,
    })
}

/// Download the best available audio stream (without video when offered by the platform)
/// to `work_dir` using `yt-dlp`, preferring the format matching `audio_format` to avoid
/// unnecessary transcoding.
#[allow(clippy::too_many_arguments)]
pub async fn download_audio<F>(
    ytdlp_bin: &str,
    ffmpeg_bin: &str,
    cache_dir: &Path,
    url: &str,
    work_dir: &Path,
    audio_format: AudioFormat,
    max_filesize_bytes: u64,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(f32) + Send,
{
    let primary_selector = match audio_format {
        AudioFormat::M4a => "ba[ext=m4a]/ba[acodec^=mp4a]/ba[ext=mp3]/ba[ext=opus]/ba/b",
        AudioFormat::Mp3 => "ba[ext=mp3]/ba[ext=m4a]/ba[ext=opus]/ba/b",
        AudioFormat::Opus => "ba[ext=opus]/ba[acodec=opus]/ba[ext=webm]/ba[ext=m4a]/ba/b",
        AudioFormat::Wav | AudioFormat::Flac => {
            "ba[ext=flac]/ba[ext=wav]/ba[ext=opus]/ba[ext=m4a]/ba/b"
        }
    };
    let format_candidates = [
        (primary_selector.to_owned(), ""),
        ("ba[protocol^=m3u8]/b[protocol^=m3u8]".to_owned(), ""),
    ];
    download_with_candidates(
        ytdlp_bin,
        ffmpeg_bin,
        cache_dir,
        url,
        work_dir,
        &format_candidates,
        None,
        max_filesize_bytes,
        timeout,
        cancel,
        on_progress,
    )
    .await
    .map(|d| d.path)
}

#[allow(clippy::too_many_arguments)]
async fn download_with_candidates<F>(
    ytdlp_bin: &str,
    ffmpeg_bin: &str,
    cache_dir: &Path,
    url: &str,
    work_dir: &Path,
    format_candidates: &[(String, &str)],
    sort_spec: Option<&str>,
    max_filesize_bytes: u64,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<DownloadedMedia, String>
where
    F: FnMut(f32) + Send,
{
    if validate_single_url(url).is_err() {
        return Err("Unsupported or invalid media URL.".to_owned());
    }
    let url_for_dns = url.to_owned();
    tokio::task::spawn_blocking(move || verify_url_resolves_public(&url_for_dns))
        .await
        .map_err(|_| "Could not validate video host.".to_owned())??;

    let deadline = tokio::time::Instant::now() + timeout;
    let mut last_err = "Failed to download media from source platform.".to_owned();
    for (attempt, (format_selector, merge_format)) in format_candidates.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("Download timed out.".to_owned());
        }
        if attempt > 0 {
            tracing::info!(attempt, merge_format = *merge_format, "retrying yt-dlp download with fallback selector");
            cleanup_source_files(work_dir).await;
        }
        match run_ytdlp_download_attempt(
            ytdlp_bin,
            ffmpeg_bin,
            cache_dir,
            url,
            work_dir,
            format_selector,
            sort_spec,
            (!merge_format.is_empty()).then_some(*merge_format),
            max_filesize_bytes,
            remaining,
            cancel,
            &mut on_progress,
        )
        .await
        {
            Ok(media) => return Ok(media),
            Err(DownloadAttemptError::Fatal(msg)) => return Err(msg),
            Err(DownloadAttemptError::Retryable(msg)) => {
                last_err = msg;
                continue;
            }
        }
    }

    Err(last_err)
}

enum DownloadAttemptError {
    Retryable(String),
    Fatal(String),
}

#[allow(clippy::too_many_arguments)]
async fn run_ytdlp_download_attempt<F>(
    ytdlp_bin: &str,
    ffmpeg_bin: &str,
    cache_dir: &Path,
    url: &str,
    work_dir: &Path,
    format_selector: &str,
    sort_spec: Option<&str>,
    merge_format: Option<&str>,
    max_filesize_bytes: u64,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<DownloadedMedia, DownloadAttemptError>
where
    F: FnMut(f32) + Send,
{
    let output_template = work_dir.join("source.%(ext)s");
    let ffmpeg_dir = Path::new(ffmpeg_bin)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    let max_filesize_arg = format!("{}M", (max_filesize_bytes / 1_000_000).max(1));

    let mut cmd = Command::new(ytdlp_bin);
    configure_base_env(&mut cmd, cache_dir);
    cmd.args([
        "--ignore-config",
        "--no-exec",
        "--no-mark-watched",
        "--no-mtime",
        "--no-warnings",
        "--no-color",
        "--no-playlist",
        "--js-runtimes",
        "node",
        "--newline",
        "--progress",
        "--progress-template",
        "download:TYDL_PCT:%(progress._percent_str)s",
        "--no-part",
        "--retries",
        "3",
        "--fragment-retries",
        "3",
        "--socket-timeout",
        "30",
        "--max-filesize",
        &max_filesize_arg,
    ]);
    if let Some(sort) = sort_spec {
        cmd.args(["-S", sort]);
    }
    if let Some(fmt) = merge_format {
        // Prefer MP4 for guaranteed H.264 + AAC selectors; use MKV for fallback codecs
        // so incompatible streams never fail merging before tydl-server transcodes them.
        cmd.args(["--merge-output-format", fmt]);
    }
    cmd.args(["-f", format_selector, "-o"]);
    cmd.arg(&output_template);

    if let Some(dir) = ffmpeg_dir {
        cmd.arg("--ffmpeg-location").arg(dir);
    }

    cmd.arg("--").arg(url);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, "failed to launch yt-dlp download");
        DownloadAttemptError::Fatal("Video downloader is temporarily unavailable.".to_owned())
    })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DownloadAttemptError::Fatal("Failed to capture downloader output.".to_owned()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| DownloadAttemptError::Fatal("Failed to capture downloader diagnostics.".to_owned()))?;

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut stderr).take(256 * 1024).read_to_end(&mut buf).await;
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut stdout_reader = BufReader::new(stdout);
    let mut line_buf = Vec::new();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    let mut stdout_open = true;
    let mut muxed_by_ytdlp = false;
    let status = loop {
        if stdout_open {
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err(DownloadAttemptError::Fatal("Cancelled".to_owned()));
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err(DownloadAttemptError::Fatal("Download timed out.".to_owned()));
                }
                read_res = read_bounded_line(&mut stdout_reader, &mut line_buf, MAX_PROGRESS_LINE_BYTES) => match read_res {
                    Ok(0) | Err(_) => {
                        stdout_open = false;
                    }
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&line_buf);
                        if is_ytdlp_ffmpeg_line(&line) {
                            muxed_by_ytdlp = true;
                        } else if let Some(pct) = parse_ytdlp_percent(&line) {
                            on_progress(pct);
                        }
                    }
                }
            }
        } else {
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err(DownloadAttemptError::Fatal("Cancelled".to_owned()));
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err(DownloadAttemptError::Fatal("Download timed out.".to_owned()));
                }
                wait_res = child.wait() => {
                    break wait_res.map_err(|e| {
                        tracing::error!(error = %e, "yt-dlp wait failed");
                        DownloadAttemptError::Fatal("Video downloader exited unexpectedly.".to_owned())
                    })?;
                }
            }
        }
    };

    let stderr_text = stderr_task.await.unwrap_or_default();
    if !status.success() {
        let lower = stderr_text.to_lowercase();
        let friendly = friendly_ytdlp_error(stderr_text.as_bytes());
        tracing::warn!(exit = ?status.code(), reason = %friendly, "yt-dlp download failed");
        if lower.contains("http error 403")
            || lower.contains("403 forbidden")
            || lower.contains("requested format is not available")
            || lower.contains("postprocessing")
        {
            return Err(DownloadAttemptError::Retryable(friendly));
        }
        return Err(DownloadAttemptError::Fatal(friendly));
    }

    let path = find_downloaded_source(work_dir).await.ok_or_else(|| {
        DownloadAttemptError::Fatal("Download completed but no valid media file was produced.".to_owned())
    })?;
    Ok(DownloadedMedia {
        path,
        muxed_by_ytdlp,
    })
}

async fn cleanup_source_files(work_dir: &Path) {
    if let Ok(mut dir) = tokio::fs::read_dir(work_dir).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("source.") {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }
}

/// Configure isolated process environment and process group for safe cancellation.
pub fn configure_base_env(cmd: &mut Command, cache_dir: &Path) {
    cmd.env("HOME", cache_dir);
    cmd.env("XDG_CACHE_HOME", cache_dir);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    #[cfg(unix)]
    // SAFETY: `libc::setpgid(0, 0)` is async-signal-safe per POSIX and places the spawned
    // child into its own process group so `terminate_child` can stop child helpers safely.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Gracefully terminate a subprocess and its dedicated process group.
pub async fn terminate_child(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        if let Ok(pgid) = libc::pid_t::try_from(pid) {
            if pgid > 0 {
                // SAFETY: `pgid` is positive and matches the child process group created in `pre_exec`.
                unsafe {
                    libc::killpg(pgid, libc::SIGTERM);
                }
                let waited = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                if waited.is_err() {
                    // SAFETY: Same validated positive process-group ID; escalate after grace period.
                    unsafe {
                        libc::killpg(pgid, libc::SIGKILL);
                    }
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                }
                return;
            }
        }
    }
    let _ = child.kill().await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

fn is_ytdlp_ffmpeg_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("[Merger]")
        || trimmed.starts_with("[FixupM3u8]")
        || trimmed.starts_with("[FixupM4a]")
        || trimmed.starts_with("[FixupDuplicateMoov]")
        || trimmed.starts_with("[FixupStretchedPcr]")
        || trimmed.starts_with("[ffmpeg]")
}

fn parse_ytdlp_percent(line: &str) -> Option<f32> {
    let raw = line.trim().strip_prefix("TYDL_PCT:")?;
    let cleaned = raw.trim().trim_end_matches('%').trim();
    let val: f32 = cleaned.parse().ok()?;
    val.is_finite().then(|| val.clamp(0.0, 100.0))
}

/// Read a single newline-delimited line capped at `max_bytes`, discarding any excess bytes
/// up to the next newline so malformed subprocess output cannot grow memory unboundedly.
pub(crate) async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<usize> {
    buf.clear();
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(total);
        }
        let nl_pos = available.iter().position(|&b| b == b'\n');
        let consume = nl_pos.map_or(available.len(), |idx| idx + 1);
        if buf.len() < max_bytes {
            let room = max_bytes - buf.len();
            let take = consume.min(room);
            buf.extend_from_slice(&available[..take]);
        }
        reader.consume(consume);
        total = total.saturating_add(consume);
        if nl_pos.is_some() {
            return Ok(total);
        }
    }
}

async fn find_downloaded_source(work_dir: &Path) -> Option<PathBuf> {
    let mut dir = tokio::fs::read_dir(work_dir).await.ok()?;
    let mut best: Option<(u64, PathBuf)> = None;
    while let Ok(Some(entry)) = dir.next_entry().await {
        let os_name = entry.file_name();
        let name = os_name.to_string_lossy();
        if !name.starts_with("source.") {
            continue;
        }
        let Ok(ft) = entry.file_type().await else {
            continue;
        };
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let ext_ok = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ALLOWED_MEDIA_EXTS.contains(&e.to_ascii_lowercase().as_str()));
        if !ext_ok {
            continue;
        }
        if ensure_file_within_dir(work_dir, &path).is_err() {
            continue;
        }
        if let Ok(meta) = tokio::fs::symlink_metadata(&path).await {
            let len = meta.len();
            if len > 0 && best.as_ref().is_none_or(|(b_len, _)| len > *b_len) {
                best = Some((len, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn sanitize_id_hint(raw: &str) -> String {
    let out: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if out.is_empty() {
        "video".to_owned()
    } else {
        out
    }
}

fn friendly_ytdlp_error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr).to_lowercase();
    if text.contains("file is larger than max-filesize") {
        return "Source video exceeds the server's maximum download size limit.".to_owned();
    }
    if text.contains("private video")
        || text.contains("sign in to confirm")
        || text.contains("login required")
    {
        return "This video requires authentication or is private and cannot be downloaded."
            .to_owned();
    }
    if text.contains("video unavailable")
        || text.contains("has been removed")
        || text.contains("http error 404")
    {
        return "Video is unavailable or has been removed.".to_owned();
    }
    if text.contains("not available in your country") || text.contains("geo-restricted") {
        return "Video is geo-restricted and cannot be accessed from this server.".to_owned();
    }
    if text.contains("drm") || text.contains("widevine") {
        return "This content is DRM-protected and cannot be downloaded.".to_owned();
    }
    if text.contains("age") && text.contains("confirm") {
        return "Video is age-restricted and requires authentication.".to_owned();
    }
    if text.contains("unable to extract") || text.contains("unsupported url") {
        return "Extractor could not retrieve this link. The platform format may have changed."
            .to_owned();
    }
    "Failed to download video from source platform.".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_ytdlp_ffmpeg_postprocessing_prefixes() {
        assert!(is_ytdlp_ffmpeg_line("[Merger] Merging formats into \"source.mp4\""));
        assert!(is_ytdlp_ffmpeg_line("  [FixupM3u8] Fixing MPEG-TS in MP4 container"));
        assert!(is_ytdlp_ffmpeg_line("[FixupM4a] Correcting container"));
        assert!(is_ytdlp_ffmpeg_line("[FixupDuplicateMoov] Fixing moov"));
        assert!(is_ytdlp_ffmpeg_line("[ffmpeg] Destination: source.mp4"));
        assert!(!is_ytdlp_ffmpeg_line("TYDL_PCT: 45.2%"));
        assert!(!is_ytdlp_ffmpeg_line("[download] 100% of 3.2MiB"));
        assert!(!is_ytdlp_ffmpeg_line("Title mentioning [Merger] in prose"));
    }
}
