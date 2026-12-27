//! FFmpeg media probing, audio-first MP4 compression, NVENC -> CPU fallback,
//! and strict post-encode file-size verification with retry tightening.
//!
//! Security: every `ffprobe` / `ffmpeg` invocation passes `-protocol_whitelist file,pipe`
//! before `-i`, runs in its own process group, uses bounded waits, and never leaks
//! internal paths or raw stderr to clients.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tydl_core::{
    compute_size_budget, mb_to_bytes, AudioFormat, AudioStrategy, EncoderKind, QualityPreset,
    SizeBudget,
};

use crate::scheduler::Scheduler;
use crate::ytdlp::{read_bounded_line, terminate_child};

const MAX_PROGRESS_LINE_BYTES: usize = 16 * 1024;

/// Probed properties of a downloaded source media file.
#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub duration_seconds: f64,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub pix_fmt: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_bitrate_bps: Option<u64>,
    pub has_audio: bool,
    pub file_size_bytes: u64,
}

/// Parameters for a single transcode operation.
pub struct TranscodeRequest<'a> {
    pub ffmpeg_bin: &'a str,
    pub input: &'a Path,
    pub output: &'a Path,
    pub work_dir: &'a Path,
    pub info: &'a MediaInfo,
    pub quality: QualityPreset,
    pub max_size_mb: Option<f64>,
    pub nvenc_available: bool,
    pub timeout: Duration,
}

/// Summary returned after successfully producing a verified MP4 output.
#[derive(Debug, Clone)]
pub struct EncodeResult {
    pub output_size_bytes: u64,
    pub encoder_used: EncoderKind,
    pub audio_strategy: AudioStrategy,
    pub audio_bitrate_kbps: Option<u32>,
    pub warning: Option<String>,
}

/// Summary returned after extracting an audio-only output file.
#[derive(Debug, Clone)]
pub struct AudioExtractResult {
    pub temp_path: std::path::PathBuf,
    pub extension: &'static str,
    pub output_size_bytes: u64,
    pub encoder_used: EncoderKind,
    pub audio_strategy: AudioStrategy,
    pub audio_bitrate_kbps: Option<u32>,
    pub warning: Option<String>,
}

/// Determine a lossless stream-copy container extension for a probed audio codec.
/// Returns `(extension, needs_faststart)` or `None` when transcoding to AAC (`.m4a`) is required.
#[must_use]
pub fn copyable_audio_container(codec: Option<&str>) -> Option<(&'static str, bool)> {
    match codec? {
        "aac" => Some(("m4a", true)),
        "mp3" => Some(("mp3", false)),
        "opus" => Some(("opus", false)),
        "vorbis" => Some(("ogg", false)),
        "flac" => Some(("flac", false)),
        _ => None,
    }
}

/// Extract audio only (strictly `-vn`) in the user-requested [`AudioFormat`].
///
/// Uses lossless stream copy (`-c:a copy`) when the source codec already matches
/// `target_format`, and falls back to bounded CPU encoding (`acquire_cpu`) with
/// high-quality codec-specific settings otherwise. Never consumes a GPU slot.
#[allow(clippy::too_many_arguments)]
pub async fn extract_audio_only<F>(
    ffmpeg_bin: &str,
    input: &Path,
    work_dir: &Path,
    info: &MediaInfo,
    target_format: AudioFormat,
    quality: QualityPreset,
    max_output_bytes: Option<u64>,
    timeout: Duration,
    scheduler: &Scheduler,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<AudioExtractResult, String>
where
    F: FnMut(f32) + Send,
{
    if !info.has_audio {
        return Err("No audio track was found in this media item.".to_owned());
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let ext = target_format.extension();
    let matches_source = info.audio_codec.as_deref() == Some(target_format.matching_codec());

    if matches_source {
        let out_path = work_dir.join(format!("audio_out.{ext}"));
        let rem_io = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem_io.is_zero() {
            return Err("Audio extraction timed out.".to_owned());
        }
        let io_permit = tokio::time::timeout(rem_io, scheduler.acquire_media_io(cancel))
            .await
            .map_err(|_| "Audio extraction timed out.".to_owned())??;
        let rem_copy = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem_copy.is_zero() {
            drop(io_permit);
            return Err("Audio extraction timed out.".to_owned());
        }
        let copy_res = run_audio_copy(
            ffmpeg_bin,
            input,
            &out_path,
            target_format.needs_faststart(),
            rem_copy,
            cancel,
        )
        .await;
        drop(io_permit);

        match copy_res {
            Ok(()) => {
                let actual = file_len(&out_path).await;
                if actual > 0 {
                    on_progress(100.0);
                    return Ok(AudioExtractResult {
                        temp_path: out_path,
                        extension: ext,
                        output_size_bytes: actual,
                        encoder_used: EncoderKind::StreamCopy,
                        audio_strategy: AudioStrategy::Copy,
                        audio_bitrate_kbps: info
                            .audio_bitrate_bps
                            .and_then(|b| u32::try_from(b / 1000).ok()),
                        warning: None,
                    });
                }
                let _ = tokio::fs::remove_file(&out_path).await;
            }
            Err(e) if e == "Cancelled" || e.contains("timed out") => {
                let _ = tokio::fs::remove_file(&out_path).await;
                return Err(e);
            }
            Err(_) => {
                let _ = tokio::fs::remove_file(&out_path).await;
                tracing::info!(
                    codec = ?info.audio_codec,
                    target = ext,
                    "audio stream copy failed; falling back to CPU audio transcode"
                );
            }
        }
    }

    // Transcode path uses CPU encoding pool (bounded by MAX_PARALLEL_CPU_ENCODINGS),
    // never occupying a GPU video-encoding slot.
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        return Err("Audio extraction timed out.".to_owned());
    }
    let _cpu_permit = tokio::time::timeout(remaining, scheduler.acquire_cpu(cancel))
        .await
        .map_err(|_| "Audio extraction timed out.".to_owned())??;

    let rem_encode = deadline.saturating_duration_since(tokio::time::Instant::now());
    if rem_encode.is_zero() {
        return Err("Audio extraction timed out.".to_owned());
    }

    let out_path = work_dir.join(format!("audio_out.{ext}"));
    let (strategy, reported_kbps) = choose_audio_transcode_params(target_format, info.audio_bitrate_bps, quality);

    if let Err(err) = run_audio_transcode(
        ffmpeg_bin,
        input,
        &out_path,
        target_format,
        info.duration_seconds,
        reported_kbps.map(u64::from),
        max_output_bytes,
        rem_encode,
        cancel,
        &mut on_progress,
    )
    .await
    {
        let _ = tokio::fs::remove_file(&out_path).await;
        return Err(err);
    }

    let actual = file_len(&out_path).await;
    if actual == 0 {
        let _ = tokio::fs::remove_file(&out_path).await;
        return Err("Extracted audio file is empty.".to_owned());
    }
    on_progress(100.0);

    Ok(AudioExtractResult {
        temp_path: out_path,
        extension: ext,
        output_size_bytes: actual,
        encoder_used: EncoderKind::Cpu,
        audio_strategy: strategy,
        audio_bitrate_kbps: reported_kbps,
        warning: None,
    })
}

fn choose_audio_transcode_params(
    target: AudioFormat,
    source_bitrate_bps: Option<u64>,
    quality: QualityPreset,
) -> (AudioStrategy, Option<u32>) {
    match target {
        AudioFormat::M4a => {
            let kbps = (choose_audio_fallback_bps(source_bitrate_bps, quality) / 1000).max(64);
            (AudioStrategy::TranscodeAac, Some(kbps as u32))
        }
        AudioFormat::Mp3 => {
            let preset_kbps = match quality {
                QualityPreset::Small => 128,
                QualityPreset::Normal => 192,
                QualityPreset::High | QualityPreset::Original => 256,
            };
            let kbps = source_bitrate_bps
                .map(|src| ((src.saturating_add(32_000)) / 1000).min(preset_kbps).max(64) as u32)
                .unwrap_or(preset_kbps as u32);
            (AudioStrategy::TranscodeMp3, Some(kbps))
        }
        AudioFormat::Opus => {
            let preset_kbps = match quality {
                QualityPreset::Small => 96,
                QualityPreset::Normal => 128,
                QualityPreset::High | QualityPreset::Original => 192,
            };
            let kbps = source_bitrate_bps
                .map(|src| ((src.saturating_add(32_000)) / 1000).min(preset_kbps).max(48) as u32)
                .unwrap_or(preset_kbps as u32);
            (AudioStrategy::TranscodeOpus, Some(kbps))
        }
        AudioFormat::Wav => (AudioStrategy::TranscodeWav, None),
        AudioFormat::Flac => (AudioStrategy::TranscodeFlac, None),
    }
}

async fn run_audio_copy(
    ffmpeg_bin: &str,
    input: &Path,
    output: &Path,
    faststart: bool,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg_bin);
    set_process_group(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(input)
    .args(["-vn", "-map", "0:a:0", "-c:a", "copy"]);
    if faststart {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|_| "Audio extraction failed.".to_owned())?;
    let mut stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        if let Some(mut s) = stderr.take() {
            let _ = tokio::io::copy(&mut s, &mut tokio::io::sink()).await;
        }
    });

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            terminate_child(&mut child).await;
            stderr_task.abort();
            return Err("Cancelled".to_owned());
        }
        r = tokio::time::timeout(timeout, child.wait()) => match r {
            Ok(Ok(s)) => s,
            Ok(Err(_)) => {
                stderr_task.abort();
                return Err("Audio extraction failed.".to_owned());
            }
            Err(_) => {
                terminate_child(&mut child).await;
                stderr_task.abort();
                return Err("Audio extraction timed out.".to_owned());
            }
        }
    };
    let _ = stderr_task.await;
    if status.success() {
        Ok(())
    } else {
        Err("Audio stream copy failed.".to_owned())
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_audio_transcode<F>(
    ffmpeg_bin: &str,
    input: &Path,
    output: &Path,
    target_format: AudioFormat,
    duration_seconds: f64,
    target_kbps: Option<u64>,
    max_output_bytes: Option<u64>,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(f32) + Send,
{
    let mut cmd = Command::new(ffmpeg_bin);
    set_process_group(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-threads",
        "2",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(input)
    .args(["-vn", "-map", "0:a:0"]);

    match target_format {
        AudioFormat::M4a => {
            let kbps = target_kbps.unwrap_or(192);
            cmd.args(["-c:a", "aac", "-b:a", &format!("{kbps}k"), "-movflags", "+faststart"]);
        }
        AudioFormat::Mp3 => {
            let kbps = target_kbps.unwrap_or(256);
            cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{kbps}k")]);
        }
        AudioFormat::Opus => {
            let kbps = target_kbps.unwrap_or(192);
            cmd.args(["-c:a", "libopus", "-b:a", &format!("{kbps}k")]);
        }
        AudioFormat::Wav => {
            cmd.args(["-c:a", "pcm_s16le"]);
        }
        AudioFormat::Flac => {
            cmd.args(["-c:a", "flac", "-compression_level", "5"]);
        }
    }

    if let Some(limit_bytes) = max_output_bytes {
        cmd.args(["-fs", &limit_bytes.max(1_000_000).to_string()]);
    }
    cmd.args(["-progress", "pipe:1", "-nostats"])
        .arg(output)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, "failed to spawn ffmpeg for audio transcode");
        "Audio encoder failed to start.".to_owned()
    })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to capture audio progress stream.".to_owned())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Failed to capture audio encoder diagnostics.".to_owned())?;

    let stderr_task = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });

    let mut stdout_reader = BufReader::new(stdout);
    let mut line_buf = Vec::new();
    let total_us = (duration_seconds * 1_000_000.0).max(1.0);
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    let mut stdout_open = true;
    let status = loop {
        if stdout_open {
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err("Cancelled".to_owned());
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err("Audio extraction timed out.".to_owned());
                }
                read_res = read_bounded_line(&mut stdout_reader, &mut line_buf, MAX_PROGRESS_LINE_BYTES) => match read_res {
                    Ok(0) | Err(_) => stdout_open = false,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&line_buf);
                        if let Some(us_str) = line.strip_prefix("out_time_us=") {
                            if let Ok(us) = us_str.trim().parse::<f64>() {
                                if us.is_finite() && us >= 0.0 {
                                    on_progress(((us / total_us) * 100.0).clamp(0.0, 99.0) as f32);
                                }
                            }
                        }
                    }
                }
            }
        } else {
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err("Cancelled".to_owned());
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    stderr_task.abort();
                    return Err("Audio extraction timed out.".to_owned());
                }
                wait_res = child.wait() => {
                    break wait_res.map_err(|e| {
                        tracing::error!(error = %e, "ffmpeg audio wait failed");
                        "Audio encoder exited unexpectedly.".to_owned()
                    })?;
                }
            }
        }
    };

    let _ = stderr_task.await;
    if !status.success() {
        tracing::warn!(exit = ?status.code(), "ffmpeg audio transcode failed");
        return Err("Audio conversion failed.".to_owned());
    }
    Ok(())
}

struct EncodePassSpec<'a> {
    ffmpeg_bin: &'a str,
    input: &'a Path,
    output: &'a Path,
    duration_seconds: f64,
    target_height: Option<u32>,
    quality: QualityPreset,
    budget: Option<&'a SizeBudget>,
    audio_strategy: AudioStrategy,
    audio_bps: Option<u64>,
    use_nvenc: bool,
    two_pass: Option<(u8, &'a Path)>,
    timeout: Duration,
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    pix_fmt: Option<String>,
    height: Option<u32>,
    bit_rate: Option<String>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
    size: Option<String>,
}

/// Probe a local media file with `ffprobe` (restricted to `file,pipe` protocols).
pub async fn probe_media(
    ffprobe_bin: &str,
    input: &Path,
    cancel: &CancellationToken,
) -> Result<MediaInfo, String> {
    let mut cmd = Command::new(ffprobe_bin);
    set_process_group(&mut cmd);
    cmd.args([
        "-v",
        "quiet",
        "-protocol_whitelist",
        "file,pipe",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(input)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, "failed to spawn ffprobe");
        "Unable to inspect downloaded media file.".to_owned()
    })?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Unable to read media probe output.".to_owned())?;

    let read_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(2 * 1024 * 1024).read_to_end(&mut buf).await;
        let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
        buf
    });

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            terminate_child(&mut child).await;
            return Err("Cancelled".to_owned());
        }
        res = tokio::time::timeout(Duration::from_secs(30), child.wait()) => match res {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                tracing::error!(error = %e, "ffprobe wait failed");
                return Err("Unable to inspect downloaded media file.".to_owned());
            }
            Err(_) => {
                terminate_child(&mut child).await;
                return Err("Media inspection timed out.".to_owned());
            }
        }
    };

    if !status.success() {
        return Err("Unable to inspect downloaded media file.".to_owned());
    }

    let stdout_bytes = read_task.await.unwrap_or_default();
    let parsed: FfprobeOutput = serde_json::from_slice(&stdout_bytes)
        .map_err(|_| "Invalid media probe output.".to_owned())?;

    let mut video_codec = None;
    let mut pix_fmt = None;
    let mut height = None;
    let mut audio_codec = None;
    let mut audio_bitrate_bps = None;
    let mut has_audio = false;
    let mut duration_seconds = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0);

    for stream in parsed.streams {
        match stream.codec_type.as_deref() {
            Some("video") if video_codec.is_none() => {
                video_codec = stream.codec_name;
                pix_fmt = stream.pix_fmt;
                height = stream.height;
                if duration_seconds <= 0.0 {
                    if let Some(d) = stream.duration.as_deref().and_then(|s| s.parse::<f64>().ok()) {
                        duration_seconds = d;
                    }
                }
            }
            Some("audio") if !has_audio => {
                has_audio = true;
                audio_codec = stream.codec_name;
                audio_bitrate_bps = stream.bit_rate.as_deref().and_then(|b| b.parse::<u64>().ok());
            }
            _ => {}
        }
    }

    let file_size_bytes = match parsed
        .format
        .as_ref()
        .and_then(|f| f.size.as_deref())
        .and_then(|s| s.parse::<u64>().ok())
    {
        Some(n) => n,
        None => tokio::fs::metadata(input)
            .await
            .map(|m| m.len())
            .unwrap_or(0),
    };

    Ok(MediaInfo {
        duration_seconds: if duration_seconds.is_finite() {
            duration_seconds.max(1.0)
        } else {
            1.0
        },
        height,
        video_codec,
        pix_fmt,
        audio_codec,
        audio_bitrate_bps,
        has_audio,
        file_size_bytes,
    })
}

/// Return `true` when the downloaded file is already a broadly compatible MP4
/// (`h264` `yuv420p` + optional `aac`) that meets the user's requested quality
/// and size constraints, so it can be delivered directly without invoking FFmpeg.
#[must_use]
pub fn can_direct_deliver_mp4(
    input: &Path,
    info: &MediaInfo,
    quality: QualityPreset,
    max_size_mb: Option<f64>,
) -> bool {
    let is_mp4_ext = input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
    if !is_mp4_ext || info.file_size_bytes == 0 {
        return false;
    }
    let is_h264_yuv420 = info.video_codec.as_deref() == Some("h264")
        && info.pix_fmt.as_deref() == Some("yuv420p");
    let is_aac_or_silent = !info.has_audio || info.audio_codec.as_deref() == Some("aac");
    let fits_height = quality
        .height_cap()
        .is_none_or(|cap| info.height.is_none_or(|h| h <= cap));
    let fits_size = max_size_mb
        .map(mb_to_bytes)
        .is_none_or(|limit| info.file_size_bytes <= limit);
    is_h264_yuv420 && is_aac_or_silent && fits_height && fits_size
}

/// Convert and compress input into a broadly compatible fast-start MP4.
///
/// Stream-copy remuxes run without consuming a GPU/CPU encoding slot.
/// Transcodes acquire permits via [`Scheduler`] and always release a failed GPU
/// permit before requesting a CPU fallback slot.
pub async fn transcode_to_mp4<F, S>(
    req: &TranscodeRequest<'_>,
    scheduler: &Scheduler,
    cancel: &CancellationToken,
    mut on_stage: S,
    mut on_progress: F,
) -> Result<EncodeResult, String>
where
    F: FnMut(f32) + Send,
    S: FnMut(EncoderKind) + Send,
{
    let is_h264_yuv420 = req.info.video_codec.as_deref() == Some("h264")
        && req.info.pix_fmt.as_deref() == Some("yuv420p");
    let is_aac = req.info.audio_codec.as_deref() == Some("aac");
    let hard_limit = req.max_size_mb.map(mb_to_bytes);
    let fits_height = req
        .quality
        .height_cap()
        .is_none_or(|cap| req.info.height.is_none_or(|h| h <= cap));
    let fits_size = hard_limit.is_none_or(|limit| req.info.file_size_bytes <= limit);

    // Fast path B: stream-copy compatible H.264 yuv420p + AAC directly into fast-start MP4.
    if is_h264_yuv420 && (!req.info.has_audio || is_aac) && fits_size && fits_height {
        on_stage(EncoderKind::StreamCopy);
        let io_permit = tokio::time::timeout(req.timeout, scheduler.acquire_media_io(cancel))
            .await
            .map_err(|_| "Video remux timed out.".to_owned())??;
        let remux_res = remux_faststart(req.ffmpeg_bin, req.input, req.output, req.timeout, cancel).await;
        drop(io_permit);
        match remux_res {
            Ok(()) => {
                let actual = file_len(req.output).await;
                if actual > 0 && hard_limit.is_none_or(|limit| actual <= limit) {
                    on_progress(100.0);
                    return Ok(EncodeResult {
                        output_size_bytes: actual,
                        encoder_used: EncoderKind::StreamCopy,
                        audio_strategy: AudioStrategy::Copy,
                        audio_bitrate_kbps: req
                            .info
                            .audio_bitrate_bps
                            .and_then(|b| u32::try_from(b / 1000).ok()),
                        warning: None,
                    });
                }
                let _ = tokio::fs::remove_file(req.output).await;
            }
            Err(e) if e == "Cancelled" || e.contains("timed out") => return Err(e),
            Err(_) => {
                let _ = tokio::fs::remove_file(req.output).await;
            }
        }
    }

    on_stage(if req.nvenc_available {
        EncoderKind::Nvenc
    } else {
        EncoderKind::Cpu
    });

    if let Some(limit_mb) = req.max_size_mb {
        return transcode_size_constrained(req, scheduler, limit_mb, cancel, &mut on_progress)
            .await;
    }

    let target_height = req
        .quality
        .height_cap()
        .and_then(|cap| target_scale_height(req.info.height, cap));
    let (audio_strategy, audio_bps) = choose_unconstrained_audio(req.info, req.quality);
    let encoder = encode_unconstrained_with_fallback(
        req,
        scheduler,
        target_height,
        audio_strategy,
        audio_bps,
        cancel,
        &mut on_progress,
    )
    .await?;

    let actual = file_len(req.output).await;
    if actual == 0 {
        return Err("Encoded MP4 file is empty.".to_owned());
    }
    on_progress(100.0);
    Ok(EncodeResult {
        output_size_bytes: actual,
        encoder_used: encoder,
        audio_strategy,
        audio_bitrate_kbps: audio_bps.map(|b| (b / 1000) as u32),
        warning: (encoder == EncoderKind::CpuFallback).then(|| {
            "GPU encoding failed for this video; automatically switched to CPU libx264.".to_owned()
        }),
    })
}

async fn transcode_size_constrained<F>(
    req: &TranscodeRequest<'_>,
    scheduler: &Scheduler,
    limit_mb: f64,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<EncodeResult, String>
where
    F: FnMut(f32) + Send,
{
    let limit_bytes = mb_to_bytes(limit_mb);
    let is_aac = req.info.audio_codec.as_deref() == Some("aac");
    let mut safety_factor = 0.94;
    let mut warnings = Vec::new();
    let mut cpu_fell_back = false;
    let passlog_prefix = req.work_dir.join("tydl_passlog");
    let deadline = tokio::time::Instant::now() + req.timeout;

    let mut permit = Some(scheduler.acquire_encoder(req.nvenc_available, cancel).await?);

    for attempt in 1..=4 {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            cleanup_passlogs(&passlog_prefix).await;
            return Err("Video compression timed out.".to_owned());
        }

        let budget = compute_size_budget(
            limit_mb,
            req.info.duration_seconds,
            req.quality,
            req.info.audio_bitrate_bps,
            safety_factor,
        );
        if !budget.feasible {
            cleanup_passlogs(&passlog_prefix).await;
            return Err(budget.infeasibility_reason.unwrap_or_else(|| {
                "Requested maximum file size is too small for this video.".to_owned()
            }));
        }

        if attempt == 1 {
            if let Some(w) = &budget.warning {
                warnings.push(w.clone());
            }
        }

        let (audio_strategy, audio_bps) = if !req.info.has_audio {
            (AudioStrategy::Copy, None)
        } else if is_aac
            && req
                .info
                .audio_bitrate_bps
                .is_some_and(|src| src <= budget.audio_bps)
        {
            (AudioStrategy::Copy, req.info.audio_bitrate_bps)
        } else {
            (AudioStrategy::TranscodeAac, Some(budget.audio_bps))
        };

        let target_height = target_scale_height(req.info.height, budget.max_height_hint);
        let holding_gpu = permit.as_ref().is_some_and(|p| p.is_gpu());

        let encoder_res = if holding_gpu && attempt == 1 {
            let spec = EncodePassSpec {
                ffmpeg_bin: req.ffmpeg_bin,
                input: req.input,
                output: req.output,
                duration_seconds: req.info.duration_seconds,
                target_height,
                quality: req.quality,
                budget: Some(&budget),
                audio_strategy,
                audio_bps,
                use_nvenc: true,
                two_pass: None,
                timeout: remaining,
            };
            match run_ffmpeg_encode(&spec, cancel, on_progress).await {
                Ok(()) => Ok(EncoderKind::Nvenc),
                Err(e) if e == "Cancelled" || e.contains("timed out") => Err(e),
                Err(_) => {
                    // Consume and release GPU slot strictly BEFORE acquiring a CPU fallback slot.
                    let gpu_permit = permit.take();
                    cpu_fell_back = true;
                    warnings.push(
                        "GPU encoding failed; automatically fell back to CPU libx264.".to_owned(),
                    );
                    let rem_for_wait =
                        deadline.saturating_duration_since(tokio::time::Instant::now());
                    if rem_for_wait.is_zero() {
                        cleanup_passlogs(&passlog_prefix).await;
                        return Err("Video compression timed out.".to_owned());
                    }
                    let wait_res = tokio::time::timeout(rem_for_wait, async {
                        match gpu_permit {
                            Some(p) => scheduler.transition_to_cpu_fallback(p, cancel).await,
                            None => scheduler.acquire_cpu(cancel).await,
                        }
                    })
                    .await;
                    let cpu_permit = match wait_res {
                        Ok(Ok(p)) => p,
                        Ok(Err(e)) => {
                            cleanup_passlogs(&passlog_prefix).await;
                            return Err(e);
                        }
                        Err(_) => {
                            cleanup_passlogs(&passlog_prefix).await;
                            return Err("Video compression timed out.".to_owned());
                        }
                    };
                    let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if rem.is_zero() {
                        cleanup_passlogs(&passlog_prefix).await;
                        return Err("Video compression timed out.".to_owned());
                    }
                    let res = run_cpu_two_pass(
                        req,
                        &passlog_prefix,
                        target_height,
                        &budget,
                        audio_strategy,
                        audio_bps,
                        rem,
                        cancel,
                        on_progress,
                    )
                    .await
                    .map(|()| EncoderKind::CpuFallback);
                    permit = Some(cpu_permit);
                    res
                }
            }
        } else {
            // If pass 1 succeeded on GPU but exceeded the size cap, drop GPU slot before CPU 2-pass.
            if holding_gpu {
                let rem_for_wait =
                    deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem_for_wait.is_zero() {
                    cleanup_passlogs(&passlog_prefix).await;
                    return Err("Video compression timed out.".to_owned());
                }
                let wait_res = tokio::time::timeout(rem_for_wait, async {
                    match permit.take() {
                        Some(p) => scheduler.transition_to_cpu_retry(p, cancel).await,
                        None => scheduler.acquire_cpu(cancel).await,
                    }
                })
                .await;
                let cpu_permit = match wait_res {
                    Ok(Ok(p)) => p,
                    Ok(Err(e)) => {
                        cleanup_passlogs(&passlog_prefix).await;
                        return Err(e);
                    }
                    Err(_) => {
                        cleanup_passlogs(&passlog_prefix).await;
                        return Err("Video compression timed out.".to_owned());
                    }
                };
                permit = Some(cpu_permit);
            }
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                cleanup_passlogs(&passlog_prefix).await;
                return Err("Video compression timed out.".to_owned());
            }
            run_cpu_two_pass(
                req,
                &passlog_prefix,
                target_height,
                &budget,
                audio_strategy,
                audio_bps,
                rem,
                cancel,
                on_progress,
            )
            .await
            .map(|()| {
                if cpu_fell_back {
                    EncoderKind::CpuFallback
                } else {
                    EncoderKind::Cpu
                }
            })
        };

        let encoder_used = match encoder_res {
            Ok(enc) => enc,
            Err(e) => {
                cleanup_passlogs(&passlog_prefix).await;
                return Err(e);
            }
        };

        let actual = file_len(req.output).await;
        if actual == 0 {
            cleanup_passlogs(&passlog_prefix).await;
            return Err("Encoded MP4 file was empty.".to_owned());
        }
        if actual <= limit_bytes {
            cleanup_passlogs(&passlog_prefix).await;
            on_progress(100.0);
            return Ok(EncodeResult {
                output_size_bytes: actual,
                encoder_used,
                audio_strategy,
                audio_bitrate_kbps: audio_bps.map(|b| (b / 1000) as u32),
                warning: (!warnings.is_empty()).then(|| warnings.join(" ")),
            });
        }

        let overshoot_ratio = (limit_bytes as f64) / (actual as f64);
        safety_factor = (safety_factor * overshoot_ratio * 0.92).clamp(0.45, 0.92);
        tracing::info!(
            attempt,
            actual_bytes = actual,
            limit_bytes,
            new_safety = safety_factor,
            "encoded file exceeded max size; retrying with tightened bitrate"
        );
        warnings.push(format!(
            "Output exceeded {limit_mb:.1} MB on pass {attempt}; re-encoded with tighter bitrate."
        ));
    }

    cleanup_passlogs(&passlog_prefix).await;
    Err(format!(
        "Could not strictly satisfy the {limit_mb:.2} MB limit after multiple passes while keeping minimum audio quality."
    ))
}

async fn encode_unconstrained_with_fallback<F>(
    req: &TranscodeRequest<'_>,
    scheduler: &Scheduler,
    target_height: Option<u32>,
    audio_strategy: AudioStrategy,
    audio_bps: Option<u64>,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<EncoderKind, String>
where
    F: FnMut(f32) + Send,
{
    let deadline = tokio::time::Instant::now() + req.timeout;
    let permit = scheduler.acquire_encoder(req.nvenc_available, cancel).await?;
    if permit.is_gpu() {
        let nv_spec = EncodePassSpec {
            ffmpeg_bin: req.ffmpeg_bin,
            input: req.input,
            output: req.output,
            duration_seconds: req.info.duration_seconds,
            target_height,
            quality: req.quality,
            budget: None,
            audio_strategy,
            audio_bps,
            use_nvenc: true,
            two_pass: None,
            timeout: req.timeout,
        };
        match run_ffmpeg_encode(&nv_spec, cancel, on_progress).await {
            Ok(()) => return Ok(EncoderKind::Nvenc),
            Err(e) if e == "Cancelled" || e.contains("timed out") => return Err(e),
            Err(_) => {
                let rem_wait = deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem_wait.is_zero() {
                    drop(permit);
                    return Err("Video compression timed out.".to_owned());
                }
                // Consumes and drops `permit` strictly before acquiring CPU fallback slot.
                let _cpu_permit = tokio::time::timeout(
                    rem_wait,
                    scheduler.transition_to_cpu_fallback(permit, cancel),
                )
                .await
                .map_err(|_| "Video compression timed out.".to_owned())??;
                let rem_encode = deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem_encode.is_zero() {
                    return Err("Video compression timed out.".to_owned());
                }
                let cpu_spec = EncodePassSpec {
                    use_nvenc: false,
                    timeout: rem_encode,
                    ..nv_spec
                };
                run_ffmpeg_encode(&cpu_spec, cancel, on_progress).await?;
                return Ok(EncoderKind::CpuFallback);
            }
        }
    }

    let cpu_spec = EncodePassSpec {
        ffmpeg_bin: req.ffmpeg_bin,
        input: req.input,
        output: req.output,
        duration_seconds: req.info.duration_seconds,
        target_height,
        quality: req.quality,
        budget: None,
        audio_strategy,
        audio_bps,
        use_nvenc: false,
        two_pass: None,
        timeout: req.timeout,
    };
    run_ffmpeg_encode(&cpu_spec, cancel, on_progress).await?;
    Ok(EncoderKind::Cpu)
}

#[allow(clippy::too_many_arguments)]
async fn run_cpu_two_pass<F>(
    req: &TranscodeRequest<'_>,
    passlog_prefix: &Path,
    target_height: Option<u32>,
    budget: &SizeBudget,
    audio_strategy: AudioStrategy,
    audio_bps: Option<u64>,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(f32) + Send,
{
    let attempt_deadline = tokio::time::Instant::now() + timeout;
    let pass1 = EncodePassSpec {
        ffmpeg_bin: req.ffmpeg_bin,
        input: req.input,
        output: req.output,
        duration_seconds: req.info.duration_seconds,
        target_height,
        quality: req.quality,
        budget: Some(budget),
        audio_strategy,
        audio_bps,
        use_nvenc: false,
        two_pass: Some((1, passlog_prefix)),
        timeout,
    };
    run_ffmpeg_encode(&pass1, cancel, &mut |p| on_progress(p * 0.45)).await?;

    let pass2_timeout = attempt_deadline.saturating_duration_since(tokio::time::Instant::now());
    if pass2_timeout.is_zero() {
        return Err("Video compression timed out.".to_owned());
    }
    let pass2 = EncodePassSpec {
        two_pass: Some((2, passlog_prefix)),
        timeout: pass2_timeout,
        ..pass1
    };
    run_ffmpeg_encode(&pass2, cancel, &mut |p| on_progress(45.0 + p * 0.54)).await
}

async fn remux_faststart(
    ffmpeg_bin: &str,
    input: &Path,
    output: &Path,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg_bin);
    set_process_group(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(input)
    .args(["-map", "0:V:0", "-map", "0:a:0?", "-c", "copy", "-movflags", "+faststart"])
    .arg(output)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|_| "Remux failed.".to_owned())?;
    let status = tokio::select! {
        _ = cancel.cancelled() => {
            terminate_child(&mut child).await;
            return Err("Cancelled".to_owned());
        }
        r = tokio::time::timeout(timeout, child.wait()) => match r {
            Ok(Ok(s)) => s,
            Ok(Err(_)) => return Err("Remux failed.".to_owned()),
            Err(_) => {
                terminate_child(&mut child).await;
                return Err("Video remux timed out.".to_owned());
            }
        }
    };
    if status.success() {
        Ok(())
    } else {
        Err("Remux failed.".to_owned())
    }
}

async fn run_ffmpeg_encode<F>(
    spec: &EncodePassSpec<'_>,
    cancel: &CancellationToken,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(f32) + Send,
{
    let mut cmd = Command::new(spec.ffmpeg_bin);
    set_process_group(&mut cmd);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    if !spec.use_nvenc {
        // Bound input decoder threads as well so parallel CPU encodes fit container CPU limits.
        cmd.args(["-threads", "2"]);
    }
    cmd.args(["-protocol_whitelist", "file,pipe", "-i"])
        .arg(spec.input)
    .args(["-map", "0:V:0"]);

    let is_pass_one = spec.two_pass.is_some_and(|(p, _)| p == 1);
    if is_pass_one {
        cmd.arg("-an");
    } else {
        cmd.args(["-map", "0:a:0?"]);
    }

    // Always ensure even dimensions for H.264 yuv420p and never upscale above source height.
    let vf = match spec.target_height {
        Some(h) => {
            let even_h = (h / 2).max(1) * 2;
            format!("scale=trunc(iw/2)*2:'min(trunc(ih/2)*2,{even_h})'")
        }
        None => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned(),
    };
    cmd.args(["-vf", &vf, "-pix_fmt", "yuv420p"]);

    apply_video_codec_args(&mut cmd, spec);

    if let Some((pass, log_prefix)) = spec.two_pass {
        cmd.args(["-pass", &pass.to_string(), "-passlogfile"])
            .arg(log_prefix);
    }

    if is_pass_one {
        cmd.args(["-f", "null", "-", "-progress", "pipe:1", "-nostats"]);
    } else {
        apply_audio_codec_args(&mut cmd, spec.audio_strategy, spec.audio_bps, spec.quality);
        cmd.args(["-movflags", "+faststart", "-progress", "pipe:1", "-nostats"])
            .arg(spec.output);
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, "failed to spawn ffmpeg");
        "Video encoder failed to start.".to_owned()
    })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to capture encoder progress stream.".to_owned())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Failed to capture encoder diagnostics.".to_owned())?;

    let stderr_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        // Drain stderr up to cap and discard remainder so ffmpeg never blocks on a full pipe.
        let mut sink = Vec::new();
        let _ = (&mut stderr).take(256 * 1024).read_to_end(&mut sink).await;
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });

    let mut stdout_reader = BufReader::new(stdout);
    let mut line_buf = Vec::new();
    let total_us = (spec.duration_seconds * 1_000_000.0).max(1.0);
    let deadline = tokio::time::sleep(spec.timeout);
    tokio::pin!(deadline);

    let mut stdout_open = true;
    let status = loop {
        if stdout_open {
            line_buf.clear();
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    return Err("Cancelled".to_owned());
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    return Err("Video compression timed out.".to_owned());
                }
                read_res = stdout_reader.read_until(b'\n', &mut line_buf) => match read_res {
                    Ok(0) | Err(_) => stdout_open = false,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&line_buf);
                        if let Some(us_str) = line.strip_prefix("out_time_us=") {
                            if let Ok(us) = us_str.trim().parse::<f64>() {
                                if us.is_finite() && us >= 0.0 {
                                    on_progress(((us / total_us) * 100.0).clamp(0.0, 99.0) as f32);
                                }
                            }
                        }
                    }
                }
            }
        } else {
            tokio::select! {
                _ = cancel.cancelled() => {
                    terminate_child(&mut child).await;
                    return Err("Cancelled".to_owned());
                }
                _ = &mut deadline => {
                    terminate_child(&mut child).await;
                    return Err("Video compression timed out.".to_owned());
                }
                wait_res = child.wait() => {
                    break wait_res.map_err(|e| {
                        tracing::error!(error = %e, "ffmpeg wait failed");
                        "Video encoder exited unexpectedly.".to_owned()
                    })?;
                }
            }
        }
    };

    let _ = stderr_task.await;
    if !status.success() {
        tracing::warn!(exit = ?status.code(), nvenc = spec.use_nvenc, "ffmpeg encode failed");
        return Err("FFmpeg encoding failed.".to_owned());
    }
    Ok(())
}

fn apply_video_codec_args(cmd: &mut Command, spec: &EncodePassSpec<'_>) {
    if spec.use_nvenc {
        cmd.args(["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr"]);
        if let Some(b) = spec.budget {
            let vkbps = (b.video_bps / 1000).max(60);
            let max_kbps = ((vkbps as f64) * 1.10).ceil() as u64;
            let buf_kbps = vkbps.saturating_mul(2);
            cmd.args([
                "-b:v",
                &format!("{vkbps}k"),
                "-maxrate",
                &format!("{max_kbps}k"),
                "-bufsize",
                &format!("{buf_kbps}k"),
            ]);
        } else {
            cmd.args(["-cq", &spec.quality.nvenc_cq().to_string(), "-b:v", "0"]);
        }
    } else {
        // Bound libx264 threads so parallel CPU encodes do not oversubscribe container CPUs.
        cmd.args(["-c:v", "libx264", "-preset", "medium", "-threads", "2"]);
        if let Some(b) = spec.budget {
            let vkbps = (b.video_bps / 1000).max(60);
            let max_kbps = ((vkbps as f64) * 1.10).ceil() as u64;
            let buf_kbps = vkbps.saturating_mul(2);
            cmd.args([
                "-b:v",
                &format!("{vkbps}k"),
                "-maxrate",
                &format!("{max_kbps}k"),
                "-bufsize",
                &format!("{buf_kbps}k"),
            ]);
        } else {
            cmd.args(["-crf", &spec.quality.x264_crf().to_string()]);
        }
    }
}

fn apply_audio_codec_args(
    cmd: &mut Command,
    strategy: AudioStrategy,
    audio_bps: Option<u64>,
    quality: QualityPreset,
) {
    match (strategy, audio_bps) {
        (AudioStrategy::Copy, _) => {
            cmd.args(["-c:a", "copy"]);
        }
        (AudioStrategy::TranscodeAac, Some(bps)) => {
            let akbps = (bps / 1000).max(48);
            cmd.args(["-c:a", "aac", "-b:a", &format!("{akbps}k")]);
        }
        (AudioStrategy::TranscodeAac, None) => {
            let akbps = (quality.target_audio_bps() / 1000).max(128);
            cmd.args(["-c:a", "aac", "-b:a", &format!("{akbps}k")]);
        }
        _ => {
            let akbps = (quality.target_audio_bps() / 1000).max(128);
            cmd.args(["-c:a", "aac", "-b:a", &format!("{akbps}k")]);
        }
    }
}

fn set_process_group(cmd: &mut Command) {
    #[cfg(unix)]
    // SAFETY: `libc::setpgid(0, 0)` is async-signal-safe per POSIX and places the spawned
    // child into its own process group so `terminate_child` can stop it cleanly.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn choose_unconstrained_audio(info: &MediaInfo, quality: QualityPreset) -> (AudioStrategy, Option<u64>) {
    if !info.has_audio {
        return (AudioStrategy::Copy, None);
    }
    if info.audio_codec.as_deref() == Some("aac") {
        return (AudioStrategy::Copy, info.audio_bitrate_bps);
    }
    let target = info
        .audio_bitrate_bps
        .map(|src| src.max(quality.target_audio_bps()).min(256_000))
        .unwrap_or_else(|| quality.target_audio_bps());
    (AudioStrategy::TranscodeAac, Some(target))
}

fn target_scale_height(source_height: Option<u32>, cap: u32) -> Option<u32> {
    match source_height {
        Some(h) if h > cap => Some(cap),
        Some(_) => None,
        None => Some(cap),
    }
}

async fn file_len(path: &Path) -> u64 {
    tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0)
}

async fn cleanup_passlogs(prefix: &Path) {
    let base = prefix.to_string_lossy();
    for suffix in ["-0.log", "-0.log.mbtree"] {
        let _ = tokio::fs::remove_file(format!("{base}{suffix}")).await;
    }
}

fn choose_audio_fallback_bps(source_bitrate_bps: Option<u64>, quality: QualityPreset) -> u64 {
    match source_bitrate_bps {
        Some(src) => quality
            .target_audio_bps()
            .min(src.saturating_add(32_000))
            .clamp(64_000, 256_000),
        None => quality.target_audio_bps().clamp(64_000, 256_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_copyable_audio_codecs_to_exact_extensions() {
        assert_eq!(copyable_audio_container(Some("aac")), Some(("m4a", true)));
        assert_eq!(copyable_audio_container(Some("mp3")), Some(("mp3", false)));
        assert_eq!(copyable_audio_container(Some("opus")), Some(("opus", false)));
        assert_eq!(copyable_audio_container(Some("vorbis")), Some(("ogg", false)));
        assert_eq!(copyable_audio_container(Some("flac")), Some(("flac", false)));
        assert_eq!(copyable_audio_container(Some("pcm_s16le")), None);
        assert_eq!(copyable_audio_container(None), None);
    }

    #[test]
    fn audio_fallback_bitrate_avoids_upscaling_low_bitrate_sources() {
        assert_eq!(choose_audio_fallback_bps(Some(64_000), QualityPreset::High), 96_000);
        assert_eq!(choose_audio_fallback_bps(Some(192_000), QualityPreset::Small), 128_000);
        assert_eq!(choose_audio_fallback_bps(Some(192_000), QualityPreset::High), 224_000);
        assert_eq!(choose_audio_fallback_bps(None, QualityPreset::Normal), 192_000);
    }

    #[test]
    fn direct_delivery_accepts_compatible_mp4_and_rejects_incompatible_or_capped() {
        let info = MediaInfo {
            duration_seconds: 30.0,
            height: Some(1080),
            video_codec: Some("h264".to_owned()),
            pix_fmt: Some("yuv420p".to_owned()),
            audio_codec: Some("aac".to_owned()),
            audio_bitrate_bps: Some(128_000),
            has_audio: true,
            file_size_bytes: 8_000_000,
        };
        assert!(can_direct_deliver_mp4(Path::new("source.mp4"), &info, QualityPreset::Original, None));
        assert!(!can_direct_deliver_mp4(Path::new("source.mkv"), &info, QualityPreset::Original, None));
        assert!(!can_direct_deliver_mp4(Path::new("source.mp4"), &info, QualityPreset::Normal, None));
        assert!(!can_direct_deliver_mp4(Path::new("source.mp4"), &info, QualityPreset::Original, Some(5.0)));
        assert!(can_direct_deliver_mp4(Path::new("source.mp4"), &info, QualityPreset::Original, Some(10.0)));
        let vp9 = MediaInfo {
            video_codec: Some("vp9".to_owned()),
            ..info
        };
        assert!(!can_direct_deliver_mp4(Path::new("source.mp4"), &vp9, QualityPreset::Original, None));
    }

    #[test]
    fn maps_all_audio_formats_to_expected_codecs_and_strategies() {
        assert_eq!(choose_audio_transcode_params(AudioFormat::M4a, Some(128_000), QualityPreset::Original).0, AudioStrategy::TranscodeAac);
        assert_eq!(choose_audio_transcode_params(AudioFormat::Mp3, Some(256_000), QualityPreset::Original), (AudioStrategy::TranscodeMp3, Some(256)));
        assert_eq!(choose_audio_transcode_params(AudioFormat::Mp3, Some(128_000), QualityPreset::Original), (AudioStrategy::TranscodeMp3, Some(160)));
        assert_eq!(choose_audio_transcode_params(AudioFormat::Opus, Some(128_000), QualityPreset::Normal), (AudioStrategy::TranscodeOpus, Some(128)));
        assert_eq!(choose_audio_transcode_params(AudioFormat::Wav, Some(128_000), QualityPreset::Original), (AudioStrategy::TranscodeWav, None));
        assert_eq!(choose_audio_transcode_params(AudioFormat::Flac, Some(128_000), QualityPreset::Original), (AudioStrategy::TranscodeFlac, None));
    }
}
