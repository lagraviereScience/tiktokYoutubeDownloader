//! Axum HTTP API routes: health, job creation, live SSE events, Range-aware download
//! streaming with retention tracking, cancellation, and heartbeat.

use std::convert::Infallible;
use std::io::SeekFrom;
use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, AUTHORIZATION, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use tydl_core::{
    ascii_header_filename, parse_links, validate_max_size_mb, AudioFormat, JobStage, QualityPreset,
};

use crate::db::JobRecord;
use crate::error::AppError;
use crate::jobs::{spawn_job, spawn_server_fallback};
use crate::retention::directory_size_bytes;
use crate::security::{ensure_file_within_dir, extract_client_ip, tokens_match};
use crate::state::AppState;

fn default_true() -> bool {
    true
}

/// Request payload for `POST /api/jobs`.
#[derive(Debug, Deserialize)]
pub struct CreateJobRequest {
    pub input: String,
    #[serde(default)]
    pub quality: QualityPreset,
    #[serde(default)]
    pub max_size_mb: Option<f64>,
    #[serde(default)]
    pub audio_only: bool,
    #[serde(default)]
    pub audio_format: AudioFormat,
    #[serde(default = "default_true")]
    pub download_entire_playlist: bool,
    #[serde(default)]
    pub prefer_direct: bool,
}

/// Response payload returned by `POST /api/jobs`.
#[derive(Debug, Serialize)]
pub struct CreateJobResponse {
    pub job: JobRecord,
    pub download_token: String,
}

/// Token query parameter for EventSource and native browser downloads.
#[derive(Debug, Deserialize)]
pub struct TokenQuery {
    pub token: Option<String>,
}

/// `GET /api/health` — Docker health check + minimal public encoder/downloader status.
pub async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let caps = state.capabilities.read().await.clone();
    let invidious = state.invidious.check_health().await;
    let status = if caps.ffmpeg_available && caps.ytdlp_available {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (
        status,
        Json(serde_json::json!({
            "status": if status == StatusCode::OK { "ok" } else { "degraded" },
            "encoder": {
                "nvenc_available": caps.nvenc_available,
                "libx264_available": caps.libx264_available,
            },
            "downloader": {
                "ytdlp_available": caps.ytdlp_available,
            },
            "invidious": {
                "enabled": invidious.enabled,
                "reachable": invidious.reachable,
            },
            "limits": {
                "max_links_per_request": state.config.max_links_per_request,
                "max_playlist_items": state.config.max_playlist_items,
                "retention_minutes": state.config.retention_minutes,
            }
        })),
    )
}

/// `POST /api/jobs` — Validate links, enforce rate/queue/disk limits, create async job.
pub async fn create_job(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<CreateJobRequest>,
) -> Result<(StatusCode, Json<CreateJobResponse>), AppError> {
    let client_ip = extract_client_ip(&headers, peer, &state.config.trusted_proxies);
    if !state.rate_limiter.check_and_record(client_ip) {
        tracing::warn!("rate limit exceeded on POST /api/jobs");
        return Err(AppError::RateLimited);
    }

    if req.input.len() > 64_000 {
        return Err(AppError::BadRequest(
            "Input is too large. Please paste fewer links.".to_owned(),
        ));
    }

    validate_audio_size_combination(req.audio_only, req.max_size_mb)
        .map_err(AppError::BadRequest)?;

    let max_size_mb = validate_max_size_mb(req.max_size_mb).map_err(AppError::BadRequest)?;
    if let Some(mb) = max_size_mb {
        let max_allowed_mb = (state.config.max_disk_usage_bytes as f64) * 0.5 / 1_000_000.0;
        if mb > max_allowed_mb {
            return Err(AppError::BadRequest(format!(
                "Maximum size per video cannot exceed {max_allowed_mb:.0} MB on this server."
            )));
        }
    }

    let parsed = parse_links(&req.input);
    if parsed.valid.is_empty() {
        let msg = if let Some(first) = parsed.invalid.first() {
            format!("No valid TikTok or YouTube URLs found. {}", first.reason)
        } else {
            "Please paste at least one TikTok or YouTube URL.".to_owned()
        };
        return Err(AppError::BadRequest(msg));
    }

    if parsed.valid.len() > state.config.max_links_per_request {
        return Err(AppError::BadRequest(format!(
            "Too many links submitted ({}). The maximum is {} per request.",
            parsed.valid.len(),
            state.config.max_links_per_request
        )));
    }

    let queue_permit = state
        .queue_semaphore
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppError::ServiceUnavailable(
                "The download queue is currently full. Please retry shortly.".to_owned(),
            )
        })?;

    let jobs_dir = state.config.jobs_dir();
    let disk_used = tokio::task::spawn_blocking(move || directory_size_bytes(&jobs_dir))
        .await
        .unwrap_or(0);
    if disk_used >= state.config.max_disk_usage_bytes {
        return Err(AppError::ServiceUnavailable(
            "Server temporary storage is currently full. Please retry after expired jobs clear."
                .to_owned(),
        ));
    }

    let mut warnings = Vec::new();
    if parsed.duplicate_count > 0 {
        warnings.push(format!(
            "Skipped {} duplicate link(s).",
            parsed.duplicate_count
        ));
    }
    if !parsed.invalid.is_empty() {
        warnings.push(format!(
            "Ignored {} invalid or unsupported entry/entries.",
            parsed.invalid.len()
        ));
    }

    let mut seen = std::collections::HashSet::new();
    let mut final_links = Vec::with_capacity(parsed.valid.len());
    let mut force_zip = false;
    for mut link in parsed.valid {
        if req.download_entire_playlist {
            if let Some(pid) = link.playlist_id.clone() {
                link.kind = tydl_core::LinkKind::Playlist;
                link.canonical_url = format!("https://www.youtube.com/playlist?list={pid}");
                link.id_hint = Some(pid);
                force_zip = true;
            }
        } else if link.kind == tydl_core::LinkKind::Playlist {
            force_zip = true;
        }
        if seen.insert(link.canonical_url.clone()) {
            final_links.push(link);
        }
    }

    let job = spawn_job(
        state,
        final_links,
        req.quality,
        max_size_mb,
        req.audio_only,
        req.audio_format,
        req.prefer_direct,
        warnings,
        force_zip,
        queue_permit,
    )
    .map_err(AppError::Internal)?;
    let download_token = job.token.clone();

    Ok((
        StatusCode::ACCEPTED,
        Json(CreateJobResponse {
            job,
            download_token,
        }),
    ))
}

/// `GET /api/jobs/:id` — Fetch current job status snapshot.
pub async fn get_job(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Json<JobRecord>, AppError> {
    let token = extract_token(&headers, query.token.as_deref());
    let job = load_authorized_job(&state, &job_id, token)?;
    Ok(Json(job))
}

/// `GET /api/jobs/:id/events` — Live SSE stream (subscribes before loading DB snapshot).
pub async fn job_events(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, AppError> {
    let sse_permit = state
        .sse_semaphore
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppError::ServiceUnavailable("Too many active progress streams. Try again shortly.".to_owned())
        })?;

    // Authorize BEFORE subscribing so unauthenticated random UUIDs cannot leak event_channels.
    let token = extract_token(&headers, query.token.as_deref());
    let _ = load_authorized_job(&state, &job_id, token)?;
    let rx = state.subscribe_job(&job_id);
    // Re-load snapshot AFTER subscribing so no update between auth and subscribe is missed.
    let initial = load_authorized_job(&state, &job_id, token)?;

    let state_for_lag = state.clone();
    let job_id_for_lag = job_id.clone();

    let event_stream = stream::unfold(
        (Some(initial), rx, false, sse_permit, state_for_lag, job_id_for_lag),
        |(first_opt, mut rx, done, permit, st, jid)| async move {
            if done {
                return None;
            }
            if let Some(first) = first_opt {
                let is_terminal = is_terminal_stage(first.stage);
                let data = serde_json::to_string(&first).ok()?;
                let ev = Event::default().event("job").data(data);
                return Some((Ok(ev), (None, rx, is_terminal, permit, st, jid)));
            }
            loop {
                match rx.recv().await {
                    Ok(snapshot) => {
                        let is_terminal = is_terminal_stage(snapshot.stage);
                        let data = serde_json::to_string(&snapshot).ok()?;
                        let ev = Event::default().event("job").data(data);
                        return Some((Ok(ev), (None, rx, is_terminal, permit, st, jid)));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if let Ok(Some(fresh)) = st.db.get_job(&jid) {
                            let is_terminal = is_terminal_stage(fresh.stage);
                            let data = serde_json::to_string(&fresh).ok()?;
                            let ev = Event::default().event("job").data(data);
                            return Some((Ok(ev), (None, rx, is_terminal, permit, st, jid)));
                        }
                        return None;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );

    Ok(Sse::new(event_stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    ))
}

/// `GET /api/jobs/:id/download` — Stream finished MP4 or ZIP with `Range` support and retention tracking.
pub async fn download_output(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Response, AppError> {
    let token = extract_token(&headers, query.token.as_deref());

    // Authorize first, then reserve download slot BEFORE opening the file to eliminate TOCTOU with cleanup.
    let _ = load_authorized_job(&state, &job_id, token)?;
    let guard = state.try_track_download(&job_id).ok_or_else(|| {
        AppError::ServiceUnavailable("Too many concurrent downloads for this job.".to_owned())
    })?;

    let job = load_authorized_job(&state, &job_id, token)?;
    if job.output_kind.as_deref() == Some("direct") {
        return Err(AppError::Conflict(
            "This job uses browser-direct delivery. Use /direct or /fallback.".to_owned(),
        ));
    }
    let Some(filename) = job.output_filename.clone() else {
        let msg = match job.stage {
            JobStage::Failed | JobStage::Cancelled => {
                "No downloadable output exists for this job."
            }
            _ => "Output file is not ready yet.",
        };
        return Err(AppError::Conflict(msg.to_owned()));
    };

    let output_dir = state.config.jobs_dir().join(&job.id).join("output");
    let candidate = output_dir.join(&filename);
    let safe_path = ensure_file_within_dir(&output_dir, &candidate).map_err(|_| AppError::NotFound)?;

    let mut file = File::open(&safe_path).await.map_err(|_| AppError::NotFound)?;
    let total_size = file.metadata().await.map_err(|_| AppError::NotFound)?.len();
    if total_size == 0 {
        return Err(AppError::NotFound);
    }

    let content_type = if job.output_kind.as_deref() == Some("zip") {
        "application/zip"
    } else {
        content_type_for_filename(&filename)
    };

    // Parse optional HTTP Range header (`bytes=start-end`) for resumable large downloads.
    let (status, start, length, content_range) = match headers.get(RANGE).and_then(|v| v.to_str().ok()) {
        Some(range_hdr) => match parse_byte_range(range_hdr, total_size) {
            Some((s, e)) => {
                let len = e - s + 1;
                (
                    StatusCode::PARTIAL_CONTENT,
                    s,
                    len,
                    Some(format!("bytes {s}-{e}/{total_size}")),
                )
            }
            None => {
                let mut resp = Response::new(Body::empty());
                *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                if let Ok(val) = HeaderValue::from_str(&format!("bytes */{total_size}")) {
                    resp.headers_mut().insert(CONTENT_RANGE, val);
                }
                return Ok(resp);
            }
        },
        None => (StatusCode::OK, 0, total_size, None),
    };

    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|_| AppError::Internal("seek failed".to_owned()))?;
    }

    // Extend retention deadline capped at absolute TTL, and atomically note delivering state.
    let _ = state.db.extend_expiry_capped(
        &job.id,
        state.config.retention_minutes,
        state.config.max_retention_minutes,
    );
    if matches!(job.stage, JobStage::Ready | JobStage::PartialFailure) {
        let _ = state.db.update_stage(&job.id, JobStage::Delivering);
    }

    let limited = file.take(length);
    let reader_stream = ReaderStream::with_capacity(limited, 64 * 1024);
    let jid_log = job.id.clone();
    let tracked_stream = stream::unfold((reader_stream, guard), move |(mut rs, guard)| {
        let jid = jid_log.clone();
        async move {
            match rs.next().await {
                Some(Ok(bytes)) => Some((Ok::<_, std::io::Error>(bytes), (rs, guard))),
                Some(Err(e)) => {
                    tracing::warn!(job_id = %jid, error = %e, "download stream I/O error");
                    Some((Err(e), (rs, guard)))
                }
                None => None,
            }
        }
    });

    let ascii_name = ascii_header_filename(&filename);
    let utf8_name = percent_encode_rfc5987(&filename);
    let disposition = format!("attachment; filename=\"{ascii_name}\"; filename*=UTF-8''{utf8_name}");

    let mut resp = Response::new(Body::from_stream(tracked_stream));
    *resp.status_mut() = status;
    let resp_headers = resp.headers_mut();
    resp_headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp_headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp_headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
    if let Some(cr) = content_range {
        if let Ok(val) = HeaderValue::from_str(&cr) {
            resp_headers.insert(CONTENT_RANGE, val);
        }
    }
    let disp_val = HeaderValue::from_str(&disposition)
        .map_err(|_| AppError::Internal("invalid Content-Disposition header".to_owned()))?;
    resp_headers.insert(CONTENT_DISPOSITION, disp_val);
    resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));

    Ok(resp)
}

/// `GET /api/jobs/:id/direct` — Short-lived, token-authenticated `302` redirect to a
/// validated, cookie-free, CDN-allowlisted MP4 media URL (never logged or persisted).
pub async fn direct_redirect(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Response, AppError> {
    let token = extract_token(&headers, query.token.as_deref());
    let job = load_authorized_job(&state, &job_id, token)?;
    if job.stage != JobStage::DirectReady {
        return Err(AppError::Conflict(
            "No active direct download is available for this job.".to_owned(),
        ));
    }
    let Some(entry) = state.get_direct_url(&job.id, chrono::Utc::now()) else {
        return Err(AppError::Conflict(
            "Direct download link expired. Use server fallback to download this video.".to_owned(),
        ));
    };
    if !crate::security::is_allowed_direct_cdn_url(&entry.url) {
        state.remove_direct_url(&job.id);
        return Err(AppError::Conflict(
            "Direct download link failed validation. Use server fallback instead.".to_owned(),
        ));
    }

    let loc = HeaderValue::from_str(&entry.url)
        .map_err(|_| AppError::Internal("Invalid redirect header".to_owned()))?;
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::FOUND;
    resp.headers_mut()
        .insert(axum::http::header::LOCATION, loc);
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp.headers_mut().insert(
        axum::http::header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(resp)
}

/// `POST /api/jobs/:id/fallback` — Seamlessly switch a `direct_ready` job to server-side
/// downloading without creating a duplicate job.
pub async fn fallback_to_server(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let token = extract_token(&headers, query.token.as_deref());
    let job = load_authorized_job(&state, &job_id, token)?;
    if job.stage != JobStage::DirectReady {
        return Err(AppError::Conflict(
            "No active direct link is available for server fallback.".to_owned(),
        ));
    }
    let jobs_dir = state.config.jobs_dir();
    let disk_used = tokio::task::spawn_blocking(move || directory_size_bytes(&jobs_dir))
        .await
        .unwrap_or(0);
    if disk_used >= state.config.max_disk_usage_bytes {
        return Err(AppError::ServiceUnavailable(
            "Server temporary storage is currently full. Please retry after expired jobs clear."
                .to_owned(),
        ));
    }
    // Acquire queue permit BEFORE consuming the direct URL so 503 never destroys the link.
    let queue_permit = state
        .queue_semaphore
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppError::ServiceUnavailable(
                "The download queue is currently full. Please retry shortly.".to_owned(),
            )
        })?;
    let Some(link) = state.take_direct_for_fallback(&job.id) else {
        return Err(AppError::Conflict(
            "Server fallback has already started or direct link expired.".to_owned(),
        ));
    };
    spawn_server_fallback(state, job.clone(), link, queue_permit).map_err(AppError::Internal)?;
    Ok(Json(serde_json::json!({
        "job_id": job.id,
        "fallback_started": true,
    })))
}

/// `POST /api/jobs/:id/cancel` — Cancel active subprocesses and clean up job state.
pub async fn cancel_job(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let token = extract_token(&headers, query.token.as_deref());
    let mut job = load_authorized_job(&state, &job_id, token)?;
    let mut cancelled = state.cancel_job(&job.id);
    if job.stage == JobStage::DirectReady {
        state.remove_direct_url(&job.id);
        job.stage = JobStage::Cancelled;
        job.error = Some("Job cancelled by user.".to_owned());
        job.updated_at = chrono::Utc::now();
        job.expires_at = chrono::Utc::now() + chrono::Duration::minutes(5);
        state.publish_job(&job);
        cancelled = true;
    }
    Ok(Json(serde_json::json!({
        "job_id": job.id,
        "cancelled": cancelled,
    })))
}

/// `POST /api/jobs/:id/heartbeat` — Extend retention (capped) only while a download stream is active.
pub async fn heartbeat(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let token = extract_token(&headers, query.token.as_deref());
    let job = load_authorized_job(&state, &job_id, token)?;
    let active = state.has_active_downloads(&job.id);
    let expires_at = if active {
        state
            .db
            .extend_expiry_capped(
                &job.id,
                state.config.retention_minutes,
                state.config.max_retention_minutes,
            )
            .map_err(AppError::Internal)?
            .unwrap_or(job.expires_at)
    } else {
        job.expires_at
    };
    Ok(Json(serde_json::json!({
        "active_download": active,
        "expires_at": expires_at.to_rfc3339(),
    })))
}

fn extract_token<'a>(headers: &'a HeaderMap, query_token: Option<&'a str>) -> Option<&'a str> {
    if let Some(auth) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth.strip_prefix("Bearer ") {
            return Some(bearer.trim());
        }
    }
    if let Some(hdr) = headers.get("x-tydl-token").and_then(|v| v.to_str().ok()) {
        return Some(hdr.trim());
    }
    query_token
}

fn load_authorized_job(
    state: &AppState,
    job_id: &str,
    provided_token: Option<&str>,
) -> Result<JobRecord, AppError> {
    // Always return uniform 404 on missing job or invalid token to avoid existence oracle.
    if uuid::Uuid::parse_str(job_id).is_err() {
        return Err(AppError::NotFound);
    }
    let job = state
        .db
        .get_job(job_id)
        .map_err(AppError::Internal)?
        .ok_or(AppError::NotFound)?;

    let Some(token) = provided_token else {
        tracing::warn!("missing download token on job request");
        return Err(AppError::NotFound);
    };
    if !tokens_match(&job.token, token) {
        tracing::warn!("invalid download token on job request");
        return Err(AppError::NotFound);
    }
    Ok(job)
}

fn parse_byte_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 || total == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total {
        return None;
    }
    let end = if end_s.is_empty() {
        total - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total - 1)
    };
    (start <= end).then_some((start, end))
}

fn is_terminal_stage(stage: JobStage) -> bool {
    matches!(
        stage,
        JobStage::Completed | JobStage::Failed | JobStage::Cancelled
    )
}

fn validate_audio_size_combination(
    audio_only: bool,
    max_size_mb: Option<f64>,
) -> Result<(), String> {
    if audio_only && max_size_mb.is_some() {
        return Err(
            "Maximum size per video cannot be combined with Audio Only mode.".to_owned(),
        );
    }
    Ok(())
}

fn content_type_for_filename(filename: &str) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "opus" => "audio/ogg; codecs=opus",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "webm" => "audio/webm",
        _ => "application/octet-stream",
    }
}

fn percent_encode_rfc5987(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_job_request_defaults_to_entire_playlist() {
        let omitted: CreateJobRequest =
            serde_json::from_str(r#"{"input":"https://www.youtube.com/watch?v=jNQXAC9IVRw"}"#)
                .unwrap();
        assert!(omitted.download_entire_playlist);
        assert_eq!(omitted.quality, QualityPreset::Original);

        let explicit_false: CreateJobRequest = serde_json::from_str(
            r#"{"input":"https://www.youtube.com/watch?v=jNQXAC9IVRw","download_entire_playlist":false}"#,
        )
        .unwrap();
        assert!(!explicit_false.download_entire_playlist);
        assert!(!explicit_false.audio_only);
    }

    #[test]
    fn maps_audio_and_video_mime_types_from_extension() {
        assert_eq!(content_type_for_filename("clip.mp4"), "video/mp4");
        assert_eq!(content_type_for_filename("track.m4a"), "audio/mp4");
        assert_eq!(content_type_for_filename("track.mp3"), "audio/mpeg");
        assert_eq!(content_type_for_filename("track.opus"), "audio/ogg; codecs=opus");
        assert_eq!(content_type_for_filename("track.ogg"), "audio/ogg");
        assert_eq!(content_type_for_filename("track.wav"), "audio/wav");
        assert_eq!(content_type_for_filename("track.flac"), "audio/flac");
        assert_eq!(content_type_for_filename("bundle.zip"), "application/zip");
        assert_eq!(content_type_for_filename("unknown.bin"), "application/octet-stream");
    }

    #[test]
    fn rejects_conflicting_audio_only_and_max_size_mb() {
        assert!(validate_audio_size_combination(true, Some(5.0)).is_err());
        assert!(validate_audio_size_combination(true, None).is_ok());
        assert!(validate_audio_size_combination(false, Some(5.0)).is_ok());
        assert!(validate_audio_size_combination(false, None).is_ok());
    }

    #[test]
    fn audio_only_and_max_size_payload_deserializes_for_validation() {
        let req: CreateJobRequest = serde_json::from_str(
            r#"{"input":"https://www.youtube.com/watch?v=jNQXAC9IVRw","audio_only":true,"max_size_mb":5}"#,
        )
        .unwrap();
        assert!(req.audio_only);
        assert_eq!(req.max_size_mb, Some(5.0));

        let ok_null: CreateJobRequest = serde_json::from_str(
            r#"{"input":"https://www.youtube.com/watch?v=jNQXAC9IVRw","audio_only":true,"max_size_mb":null}"#,
        )
        .unwrap();
        assert!(ok_null.audio_only);
        assert!(ok_null.max_size_mb.is_none());
    }
}
