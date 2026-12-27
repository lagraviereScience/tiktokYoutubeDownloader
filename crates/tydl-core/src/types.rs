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
///
/// `Original` (default) downloads compatible MP4 media directly without resizing
/// or re-encoding, falling back to stream-copy remuxing when only the container
/// differs and transcoding only when codecs are incompatible with MP4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    #[default]
    Original,
    Small,
    Normal,
    High,
}

impl QualityPreset {
    /// Optional maximum vertical resolution cap (`None` preserves original resolution).
    #[must_use]
    pub const fn height_cap(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Small => Some(480),
            Self::Normal => Some(720),
            Self::High => Some(1080),
        }
    }

    /// Maximum vertical resolution cap (never upscaled beyond source).
    #[must_use]
    pub const fn max_height(self) -> u32 {
        match self {
            Self::Original => 4320,
            Self::Small => 480,
            Self::Normal => 720,
            Self::High => 1080,
        }
    }

    /// Target CRF for software `libx264` when transcoding is required.
    #[must_use]
    pub const fn x264_crf(self) -> u8 {
        match self {
            Self::Original => 19,
            Self::Small => 28,
            Self::Normal => 23,
            Self::High => 19,
        }
    }

    /// Target CQ for hardware `h264_nvenc` when transcoding is required.
    #[must_use]
    pub const fn nvenc_cq(self) -> u8 {
        match self {
            Self::Original => 21,
            Self::Small => 31,
            Self::Normal => 25,
            Self::High => 21,
        }
    }

    /// Preferred audio bitrate (bps) when transcoding is required.
    #[must_use]
    pub const fn target_audio_bps(self) -> u64 {
        match self {
            Self::Original => 256_000,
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

/// Encoding/processing path actually used for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderKind {
    Direct,
    StreamCopy,
    Nvenc,
    Cpu,
    CpuFallback,
}

/// User-selectable output format for Audio Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    #[default]
    M4a,
    Mp3,
    Opus,
    Wav,
    Flac,
}

impl AudioFormat {
    /// File extension without leading dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
            Self::Wav => "wav",
            Self::Flac => "flac",
        }
    }

    /// Matching `ffprobe` codec name eligible for lossless `-c:a copy` without transcoding.
    #[must_use]
    pub const fn matching_codec(self) -> &'static str {
        match self {
            Self::M4a => "aac",
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
            Self::Wav => "pcm_s16le",
            Self::Flac => "flac",
        }
    }

    /// Whether FFmpeg should write `-movflags +faststart` for this container.
    #[must_use]
    pub const fn needs_faststart(self) -> bool {
        matches!(self, Self::M4a)
    }

    /// HTTP `Content-Type` header value matching the container/codec.
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::M4a => "audio/mp4",
            Self::Mp3 => "audio/mpeg",
            Self::Opus => "audio/ogg; codecs=opus",
            Self::Wav => "audio/wav",
            Self::Flac => "audio/flac",
        }
    }
}

/// Audio processing strategy used for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioStrategy {
    Copy,
    TranscodeAac,
    TranscodeMp3,
    TranscodeOpus,
    TranscodeWav,
    TranscodeFlac,
}

/// Overall job lifecycle stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Queued,
    ResolvingUrls,
    ExtractingPlaylists,
    ExtractingDirectUrl,
    DirectReady,
    Downloading,
    Remuxing,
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
    Remuxing,
    Compressing,
    Verifying,
    Ready,
    Failed,
    Cancelled,
}
