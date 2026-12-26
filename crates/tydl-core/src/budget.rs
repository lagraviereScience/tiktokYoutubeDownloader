//! Audio-first MP4 file-size budget and bitrate calculations.

use crate::types::{QualityPreset, SizeBudget};

/// Conservative bytes per MB (decimal SI megabyte = 1,000,000 bytes).
/// Guarantees outputs are strictly under both decimal MB and binary MiB labels.
pub const BYTES_PER_MB: u64 = 1_000_000;

/// Minimum allowed max-size input in MB.
pub const MIN_MAX_SIZE_MB: f64 = 0.5;

/// Maximum allowed max-size input in MB.
pub const MAX_MAX_SIZE_MB: f64 = 10_000.0;

/// MP4 container overhead ratio reserved before allocating media bits.
pub const CONTAINER_OVERHEAD_RATIO: f64 = 0.04;

/// Fixed safety margin for MP4 moov atom & muxer padding (bytes).
pub const FIXED_OVERHEAD_BYTES: u64 = 200_000;

/// Minimum reasonable audio bitrate floor (bps) before reporting infeasibility.
pub const MIN_AUDIO_BPS: u64 = 48_000;

/// Minimum viable video bitrate floor (bps) before reporting infeasibility.
pub const MIN_VIDEO_BPS: u64 = 60_000;

/// Ordered audio bitrate ladder (highest to lowest) to protect audio fidelity first.
pub const AUDIO_LADDER_BPS: &[u64] = &[256_000, 192_000, 160_000, 128_000, 96_000, 64_000, 48_000];

/// Validate optional user-supplied `max_size_mb`.
pub fn validate_max_size_mb(value: Option<f64>) -> Result<Option<f64>, String> {
    match value {
        None => Ok(None),
        Some(v) if !v.is_finite() => Err("Maximum size must be a valid number".to_owned()),
        Some(v) if v < MIN_MAX_SIZE_MB => {
            Err(format!("Maximum size must be at least {MIN_MAX_SIZE_MB} MB"))
        }
        Some(v) if v > MAX_MAX_SIZE_MB => {
            Err(format!("Maximum size cannot exceed {MAX_MAX_SIZE_MB} MB"))
        }
        Some(v) => Ok(Some(v)),
    }
}

/// Convert a decimal MB cap into strict target bytes.
#[must_use]
pub fn mb_to_bytes(mb: f64) -> u64 {
    (mb.max(0.0) * (BYTES_PER_MB as f64)).floor() as u64
}

/// Compute an audio-first bitrate budget for a video of `duration_seconds` capped at `max_size_mb`.
///
/// `source_audio_bps` is optional metadata from ffprobe; when present and compatible, it guides
/// audio preservation without downgrading audio unnecessarily.
#[must_use]
pub fn compute_size_budget(
    max_size_mb: f64,
    duration_seconds: f64,
    quality: QualityPreset,
    source_audio_bps: Option<u64>,
    safety_factor: f64,
) -> SizeBudget {
    let safe_max_mb = if max_size_mb.is_finite() {
        max_size_mb.max(0.0)
    } else {
        0.0
    };
    let hard_limit_bytes = mb_to_bytes(safe_max_mb);
    let safe_duration = if duration_seconds.is_finite() {
        duration_seconds.max(1.0)
    } else {
        1.0
    };
    let clamped_factor = if safety_factor.is_finite() {
        safety_factor.clamp(0.45, 0.98)
    } else {
        0.90
    };

    // Reserve container overhead plus any retry safety tightening.
    let proportional_overhead = (hard_limit_bytes as f64 * CONTAINER_OVERHEAD_RATIO).ceil() as u64;
    let container_overhead_bytes = proportional_overhead.saturating_add(FIXED_OVERHEAD_BYTES);
    let raw_media_bytes = hard_limit_bytes.saturating_sub(container_overhead_bytes);
    let available_media_bytes = ((raw_media_bytes as f64) * clamped_factor).floor() as u64;

    if available_media_bytes == 0 {
        return SizeBudget {
            feasible: false,
            hard_limit_bytes,
            container_overhead_bytes,
            available_media_bytes: 0,
            audio_bps: 0,
            video_bps: 0,
            max_height_hint: 240,
            audio_reduced: true,
            warning: None,
            infeasibility_reason: Some(format!(
                "Requested limit ({max_size_mb:.2} MB) is too small even for MP4 container overhead."
            )),
        };
    }

    let total_bps = ((available_media_bytes as f64) * 8.0 / safe_duration).floor() as u64;
    let preferred_audio = source_audio_bps
        .unwrap_or_else(|| quality.target_audio_bps())
        .min(quality.target_audio_bps().max(192_000));

    // Try audio bitrates from highest to lowest, ensuring at least MIN_VIDEO_BPS remains.
    let mut chosen_audio = None;
    for &candidate in AUDIO_LADDER_BPS {
        if candidate > preferred_audio {
            continue;
        }
        if total_bps >= candidate.saturating_add(MIN_VIDEO_BPS) {
            chosen_audio = Some(candidate);
            break;
        }
    }

    let Some(audio_bps) = chosen_audio else {
        let min_media_bytes =
            ((MIN_AUDIO_BPS + MIN_VIDEO_BPS) as f64 * safe_duration / 8.0) / clamped_factor;
        let min_needed_bytes =
            ((min_media_bytes + FIXED_OVERHEAD_BYTES as f64) / (1.0 - CONTAINER_OVERHEAD_RATIO))
                .ceil() as u64;
        let min_needed_mb = (min_needed_bytes as f64) / (BYTES_PER_MB as f64);
        return SizeBudget {
            feasible: false,
            hard_limit_bytes,
            container_overhead_bytes,
            available_media_bytes,
            audio_bps: 0,
            video_bps: 0,
            max_height_hint: 240,
            audio_reduced: true,
            warning: None,
            infeasibility_reason: Some(format!(
                "Requested limit ({max_size_mb:.2} MB) is too small for this {:.0}s video while keeping minimum audio ({} kbps) and video ({} kbps). Needs at least ~{min_needed_mb:.1} MB.",
                safe_duration,
                MIN_AUDIO_BPS / 1000,
                MIN_VIDEO_BPS / 1000,
            )),
        };
    };

    let video_bps = total_bps.saturating_sub(audio_bps);
    let audio_reduced = source_audio_bps
        .map(|src| audio_bps + 8_000 < src)
        .unwrap_or_else(|| audio_bps < quality.target_audio_bps());

    // Scale resolution ceiling responsibly within the video bitrate budget so pixels don't block up.
    let max_height_hint = select_height_for_bitrate(video_bps, quality);

    let warning = if audio_reduced {
        Some(format!(
            "Audio bitrate lowered to {} kbps to fit strictly within {max_size_mb:.2} MB.",
            audio_bps / 1000
        ))
    } else if quality != QualityPreset::Original && max_height_hint < quality.max_height() {
        Some(format!(
            "Resolution capped at {max_height_hint}p to preserve audio quality within {max_size_mb:.2} MB."
        ))
    } else {
        None
    };

    SizeBudget {
        feasible: true,
        hard_limit_bytes,
        container_overhead_bytes,
        available_media_bytes,
        audio_bps,
        video_bps,
        max_height_hint,
        audio_reduced,
        warning,
        infeasibility_reason: None,
    }
}

/// Select an appropriate max vertical resolution for the allocated video bitrate and preset.
#[must_use]
pub fn select_height_for_bitrate(video_bps: u64, quality: QualityPreset) -> u32 {
    let preset_cap = quality.max_height();
    let bitrate_cap = if video_bps >= 12_000_000 {
        2160
    } else if video_bps >= 6_000_000 {
        1440
    } else if video_bps >= 2_400_000 {
        1080
    } else if video_bps >= 900_000 {
        720
    } else if video_bps >= 350_000 {
        480
    } else {
        360
    };
    preset_cap.min(bitrate_cap)
}

/// Format bytes cleanly in decimal MB / KB for UI display.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_mb_60s_video_preserves_high_audio() {
        let b = compute_size_budget(9.0, 60.0, QualityPreset::Normal, Some(128_000), 0.94);
        assert!(b.feasible);
        assert_eq!(b.hard_limit_bytes, 9_000_000);
        assert!(b.audio_bps >= 128_000);
        assert!(b.video_bps >= 600_000);
        assert!(!b.audio_reduced);
    }

    #[test]
    fn impossible_budget_reports_infeasible() {
        let b = compute_size_budget(1.0, 3600.0, QualityPreset::High, Some(192_000), 0.94);
        assert!(!b.feasible);
        assert!(b.infeasibility_reason.is_some());
    }

    #[test]
    fn tight_budget_lowers_audio_with_warning() {
        let b = compute_size_budget(2.5, 120.0, QualityPreset::High, Some(192_000), 0.94);
        assert!(b.feasible);
        assert!(b.audio_reduced);
        assert!(b.warning.is_some());
    }

    #[test]
    fn rejects_invalid_max_size_inputs() {
        assert!(validate_max_size_mb(Some(f64::NAN)).is_err());
        assert!(validate_max_size_mb(Some(0.1)).is_err());
        assert!(validate_max_size_mb(Some(50_000.0)).is_err());
        assert_eq!(validate_max_size_mb(Some(9.0)).unwrap(), Some(9.0));
        assert_eq!(validate_max_size_mb(None).unwrap(), None);
    }

    #[test]
    fn per_video_budget_is_independent_of_other_items() {
        let video_a = compute_size_budget(5.0, 60.0, QualityPreset::Normal, Some(128_000), 0.94);
        let video_b = compute_size_budget(5.0, 120.0, QualityPreset::Normal, Some(128_000), 0.94);
        assert!(video_a.feasible && video_b.feasible);
        assert_eq!(video_a.hard_limit_bytes, 5_000_000);
        assert_eq!(video_b.hard_limit_bytes, 5_000_000);
        // A longer clip gets a lower video bitrate while keeping the full 5 MB cap for itself.
        assert!(video_b.video_bps < video_a.video_bps);
    }

    #[test]
    fn original_preset_allows_high_res_and_avoids_spurious_cap_warning() {
        let b = compute_size_budget(100.0, 60.0, QualityPreset::Original, Some(192_000), 0.94);
        assert!(b.feasible);
        assert!(b.max_height_hint >= 1440);
        assert!(b.warning.is_none());
    }
}
