//! Shared domain types for TYDL backend and WASM frontend.

use serde::{Deserialize, Serialize};

/// Supported source platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "youtube")]
    YouTube,
    #[serde(rename = "tiktok")]
    TikTok,
}

impl Platform {
    /// Human-readable label for display.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::TikTok => "TikTok",
        }
    }
}

/// Kind of supported media URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Video,
    Playlist,
}

/// User-selectable video quality presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    Small,
    #[default]
    Normal,
    High,
}

impl QualityPreset {
    /// Maximum vertical resolution cap (never upscaled beyond source).
    #[must_use]
    pub const fn max_height(self) -> u32 {
        match self {
            Self::Small => 480,
            Self::Normal => 720,
            Self::High => 1080,
        }
    }

    /// Target CRF for software `libx264` when no hard file-size limit is active.
    #[must_use]
    pub const fn x264_crf(self) -> u8 {
        match self {
            Self::Small => 28,
            Self::Normal => 23,
            Self::High => 19,
        }
    }

    /// Target CQ for hardware `h264_nvenc` when no hard file-size limit is active.
    #[must_use]
    pub const fn nvenc_cq(self) -> u8 {
        match self {
            Self::Small => 31,
            Self::Normal => 25,
            Self::High => 21,
        }
    }

    /// Preferred audio bitrate (bps) when transcoding is required.
    #[must_use]
    pub const fn target_audio_bps(self) -> u64 {
        match self {
            Self::Small => 128_000,
            Self::Normal => 192_000,
            Self::High => 256_000,
        }
    }
}

/// A validated, canonicalized media link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedLink {
    pub raw: String,
    pub canonical_url: String,
    pub platform: Platform,
    pub kind: LinkKind,
    pub id_hint: Option<String>,
    #[serde(default)]
    pub playlist_id: Option<String>,
}

/// A rejected input token with a clear user-facing reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidLink {
    pub raw: String,
    pub reason: String,
}

/// Full result of parsing the Link Area input text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedInput {
    pub valid: Vec<ValidatedLink>,
    pub invalid: Vec<InvalidLink>,
    pub duplicate_count: usize,
    pub youtube_video_count: usize,
    pub youtube_playlist_count: usize,
    pub tiktok_count: usize,
}

/// Summary of an audio-first MP4 encoding budget calculation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeBudget {
    pub feasible: bool,
    pub hard_limit_bytes: u64,
    pub container_overhead_bytes: u64,
    pub available_media_bytes: u64,
    pub audio_bps: u64,
    pub video_bps: u64,
    pub max_height_hint: u32,
    pub audio_reduced: bool,
    pub warning: Option<String>,
    pub infeasibility_reason: Option<String>,
}

/// Encoding engine actually used for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderKind {
    Nvenc,
    Cpu,
    CpuFallback,
    StreamCopy,
}

/// Audio processing strategy used for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioStrategy {
    Copy,
    TranscodeAac,
}

/// Overall job lifecycle stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Queued,
    ResolvingUrls,
    ExtractingPlaylists,
    Downloading,
    Compressing,
    PackagingZip,
    Ready,
    Delivering,
    Completed,
    PartialFailure,
    Failed,
    Cancelled,
}

/// Per-video processing status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Pending,
    Downloading,
    Compressing,
    Verifying,
    Ready,
    Failed,
    Cancelled,
}
