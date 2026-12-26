//! WebAssembly bindings for client-side link parsing, validation, and MP4 size-budget estimation.

use tydl_core::{
    compute_size_budget, format_bytes, parse_links, sanitize_mp4_filename, validate_max_size_mb,
    QualityPreset,
};
use wasm_bindgen::prelude::*;

/// Parse raw Link Area input and return JSON-serialized `ParsedInput`.
#[wasm_bindgen]
pub fn parse_links_json(input: &str) -> String {
    let parsed = parse_links(input);
    serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_owned())
}

/// Validate an optional max file size (MB). Returns JSON `{ "ok": bool, "error": string | null }`.
#[wasm_bindgen]
pub fn validate_max_size_json(mb: f64) -> String {
    match validate_max_size_mb(Some(mb)) {
        Ok(_) => r#"{"ok":true,"error":null}"#.to_owned(),
        Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
    }
}

/// Estimate an audio-first size budget for previewing strict size constraints in the UI.
#[wasm_bindgen]
pub fn estimate_size_budget_json(max_size_mb: f64, duration_seconds: f64, quality: &str) -> String {
    if let Err(err) = validate_max_size_mb(Some(max_size_mb)) {
        return serde_json::json!({
            "feasible": false,
            "hard_limit_bytes": 0,
            "container_overhead_bytes": 0,
            "available_media_bytes": 0,
            "audio_bps": 0,
            "video_bps": 0,
            "max_height_hint": 360,
            "audio_reduced": false,
            "warning": null,
            "infeasibility_reason": err
        })
        .to_string();
    }
    let preset = match quality {
        "small" => QualityPreset::Small,
        "normal" => QualityPreset::Normal,
        "high" => QualityPreset::High,
        _ => QualityPreset::Original,
    };
    let safe_dur = if duration_seconds.is_finite() {
        duration_seconds.max(1.0)
    } else {
        60.0
    };
    let budget = compute_size_budget(max_size_mb, safe_dur, preset, None, 0.94);
    serde_json::to_string(&budget).unwrap_or_else(|_| "{}".to_owned())
}

/// Format bytes into a concise human-readable decimal label.
#[wasm_bindgen]
pub fn format_bytes_label(bytes: f64) -> String {
    let clamped = if bytes.is_finite() && bytes >= 0.0 {
        bytes.floor() as u64
    } else {
        0
    };
    format_bytes(clamped)
}

/// Preview a sanitized MP4 filename for a given title.
#[wasm_bindgen]
pub fn preview_filename(title: &str, fallback_id: &str) -> String {
    sanitize_mp4_filename(title, fallback_id)
}
