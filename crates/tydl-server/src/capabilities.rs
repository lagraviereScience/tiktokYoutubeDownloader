//! Runtime capability probing for FFmpeg NVENC, libx264, and yt-dlp.

use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;

use crate::config::AppConfig;

/// Snapshot of probed media runtime capabilities.
#[derive(Debug, Clone, Serialize)]
pub struct MediaCapabilities {
    pub ffmpeg_available: bool,
    pub ffmpeg_version: String,
    pub ytdlp_available: bool,
    pub ytdlp_version: String,
    pub nvenc_available: bool,
    pub nvenc_reason: Option<String>,
    pub libx264_available: bool,
}

/// Probe installed tools and execute a real 1-frame `h264_nvenc` test encode when GPU is enabled.
pub async fn probe_capabilities(config: &AppConfig) -> MediaCapabilities {
    let ffmpeg_version = read_first_line(&config.ffmpeg_bin, &["-version"]).await;
    let ffmpeg_available = ffmpeg_version.is_some();
    let ytdlp_version = read_first_line(&config.ytdlp_bin, &["--version"]).await;
    let ytdlp_available = ytdlp_version.is_some();

    let encoders_out = run_output(&config.ffmpeg_bin, &["-hide_banner", "-encoders"]).await;
    let libx264_available = encoders_out
        .as_deref()
        .is_some_and(|s| s.contains("libx264"));
    let nvenc_listed = encoders_out
        .as_deref()
        .is_some_and(|s| s.contains("h264_nvenc"));

    let (nvenc_available, nvenc_reason) = if !config.enable_gpu {
        (false, Some("Disabled by configuration".to_owned()))
    } else if !ffmpeg_available {
        (false, Some("FFmpeg binary unavailable".to_owned()))
    } else if !nvenc_listed {
        (false, Some("FFmpeg build lacks h264_nvenc encoder".to_owned()))
    } else {
        test_nvenc_encode(&config.ffmpeg_bin).await
    };

    tracing::info!(
        ffmpeg = ffmpeg_available,
        ytdlp = ytdlp_available,
        nvenc = nvenc_available,
        libx264 = libx264_available,
        nvenc_reason = ?nvenc_reason,
        "media capability probe complete"
    );

    MediaCapabilities {
        ffmpeg_available,
        ffmpeg_version: ffmpeg_version.unwrap_or_else(|| "unavailable".to_owned()),
        ytdlp_available,
        ytdlp_version: ytdlp_version.unwrap_or_else(|| "unavailable".to_owned()),
        nvenc_available,
        nvenc_reason,
        libx264_available,
    }
}

/// Attempt a tiny real 1-frame encode with `h264_nvenc` inside the container.
async fn test_nvenc_encode(ffmpeg_bin: &str) -> (bool, Option<String>) {
    let mut cmd = Command::new(ffmpeg_bin);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=256x144:r=1:d=1",
        "-frames:v",
        "1",
        "-c:v",
        "h264_nvenc",
        "-f",
        "null",
        "-",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    match tokio::time::timeout(Duration::from_secs(12), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => (true, None),
        Ok(Ok(out)) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let first = err.lines().next().unwrap_or("NVENC initialization failed");
            (false, Some(first.chars().take(160).collect()))
        }
        Ok(Err(_)) => (false, Some("Failed to execute FFmpeg NVENC probe".to_owned())),
        Err(_) => (false, Some("FFmpeg NVENC probe timed out".to_owned())),
    }
}

async fn read_first_line(bin: &str, args: &[&str]) -> Option<String> {
    let out = run_output(bin, args).await?;
    out.lines().next().map(|l| l.trim().to_owned())
}

async fn run_output(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(10), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}
