//! Shared TYDL core library used by both `tydl-server` and `tydl-wasm`.

pub mod budget;
pub mod sanitize;
pub mod types;
pub mod url_parser;

pub use budget::{
    compute_size_budget, format_bytes, mb_to_bytes, validate_max_size_mb, BYTES_PER_MB,
    MAX_MAX_SIZE_MB, MIN_MAX_SIZE_MB,
};
pub use sanitize::{
    ascii_header_filename, sanitize_media_filename, sanitize_mp4_filename, sanitize_stem,
    unique_media_filename, unique_mp4_filename,
};
pub use types::{
    AudioFormat, AudioStrategy, EncoderKind, InvalidLink, ItemStatus, JobStage, LinkKind,
    ParsedInput, Platform, QualityPreset, SizeBudget, ValidatedLink,
};
pub use url_parser::{
    is_valid_yt_id, parse_links, validate_single_url, DEFAULT_MAX_LINKS, MAX_URL_LENGTH,
};
