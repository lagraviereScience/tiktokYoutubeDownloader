//! Environment-driven server configuration with safe defaults and bounds checks.

use std::env;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

/// Runtime configuration loaded from environment variables.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub static_dir: PathBuf,
    pub max_concurrent_jobs: usize,
    pub max_queued_jobs: usize,
    pub max_parallel_downloads: usize,
    pub max_parallel_gpu_encodings: usize,
    pub max_parallel_cpu_encodings: usize,
    pub max_links_per_request: usize,
    pub max_playlist_items: usize,
    pub max_total_items_per_job: usize,
    pub max_source_filesize_bytes: u64,
    pub job_timeout_seconds: u64,
    pub item_timeout_seconds: u64,
    pub max_disk_usage_bytes: u64,
    pub rate_limit_per_minute: u32,
    pub retention_minutes: i64,
    pub max_retention_minutes: i64,
    pub cleanup_interval_seconds: u64,
    pub max_sse_connections: usize,
    pub max_downloads_per_job: usize,
    pub trusted_proxies: Vec<IpCidr>,
    pub ytdlp_bin: String,
    pub ffmpeg_bin: String,
    pub ffprobe_bin: String,
    pub enable_gpu: bool,
    pub prefer_invidious: bool,
    pub invidious_internal_url: Option<String>,
    pub invidious_public_url: Option<String>,
    pub invidious_timeout_seconds: u64,
}

/// Simple IPv4/IPv6 CIDR prefix for trusted reverse-proxy matching.
#[derive(Debug, Clone, Copy)]
pub struct IpCidr {
    pub network: IpAddr,
    pub prefix_len: u8,
}

impl IpCidr {
    /// Parse `"172.16.0.0/12"` or single IP `"127.0.0.1"`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        if let Some((ip_s, pfx_s)) = s.split_once('/') {
            let network: IpAddr = ip_s.trim().parse().ok()?;
            let max_pfx = match network {
                IpAddr::V4(_) => 32,
                IpAddr::V6(_) => 128,
            };
            let prefix_len: u8 = pfx_s.trim().parse().ok()?;
            if prefix_len > max_pfx {
                return None;
            }
            Some(Self {
                network,
                prefix_len,
            })
        } else {
            let network: IpAddr = s.parse().ok()?;
            let prefix_len = match network {
                IpAddr::V4(_) => 32,
                IpAddr::V6(_) => 128,
            };
            Some(Self {
                network,
                prefix_len,
            })
        }
    }

    /// Return `true` if `ip` belongs to this CIDR range.
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip) {
            (IpAddr::V4(net), IpAddr::V4(addr)) => {
                if self.prefix_len == 0 {
                    return true;
                }
                let mask = u32::MAX << (32 - self.prefix_len);
                (u32::from(net) & mask) == (u32::from(addr) & mask)
            }
            (IpAddr::V6(net), IpAddr::V6(addr)) => {
                if self.prefix_len == 0 {
                    return true;
                }
                let mask = u128::MAX << (128 - self.prefix_len);
                (u128::from(net) & mask) == (u128::from(addr) & mask)
            }
            _ => false,
        }
    }
}

impl AppConfig {
    /// Load configuration from process environment variables with validated defaults.
    pub fn from_env() -> Result<Self, String> {
        let bind_raw = env_string("TYDL_BIND_ADDR", "0.0.0.0:8080");
        let bind_addr: SocketAddr = bind_raw
            .parse()
            .map_err(|e| format!("Invalid TYDL_BIND_ADDR '{bind_raw}': {e}"))?;

        let max_disk_usage_mb = env_u64("TYDL_MAX_DISK_USAGE_MB", 8192).clamp(256, 512_000);
        let max_source_mb = env_u64("TYDL_MAX_SOURCE_FILESIZE_MB", 2048).clamp(64, max_disk_usage_mb);
        let retention_minutes = env_i64("TYDL_RETENTION_MINUTES", 60).clamp(1, 10_080);
        let max_retention_minutes =
            env_i64("TYDL_MAX_RETENTION_MINUTES", retention_minutes.saturating_mul(4))
                .max(retention_minutes);

        let invidious_public_url = env_opt_string("TYDL_INVIDIOUS_PUBLIC_URL").and_then(|u| {
            if u.starts_with("https://") {
                Some(u)
            } else {
                tracing::warn!("TYDL_INVIDIOUS_PUBLIC_URL ignored because it does not use https://");
                None
            }
        });

        let invidious_internal_url = env_opt_string("TYDL_INVIDIOUS_INTERNAL_URL").and_then(|u| {
            if u.starts_with("http://") || u.starts_with("https://") {
                Some(u)
            } else {
                tracing::warn!("TYDL_INVIDIOUS_INTERNAL_URL ignored because scheme is invalid");
                None
            }
        });

        let trusted_raw = env_string(
            "TYDL_TRUSTED_PROXIES",
            "127.0.0.1/32,::1/128,172.16.0.0/12,10.0.0.0/8,192.168.0.0/16",
        );
        let trusted_proxies = trusted_raw
            .split(',')
            .filter_map(IpCidr::parse)
            .collect();

        Ok(Self {
            bind_addr,
            data_dir: PathBuf::from(env_string("TYDL_DATA_DIR", "/data")),
            static_dir: PathBuf::from(env_string("TYDL_STATIC_DIR", "/app/static")),
            max_concurrent_jobs: env_usize("TYDL_MAX_CONCURRENT_JOBS", 3).clamp(1, 32),
            max_queued_jobs: env_usize("TYDL_MAX_QUEUED_JOBS", 12).clamp(1, 100),
            max_parallel_downloads: env_positive_usize("MAX_PARALLEL_DOWNLOADS", 10, 64),
            max_parallel_gpu_encodings: env_positive_usize("MAX_PARALLEL_GPU_ENCODINGS", 4, 32),
            max_parallel_cpu_encodings: env_positive_usize("MAX_PARALLEL_CPU_ENCODINGS", 3, 32),
            max_links_per_request: env_usize("TYDL_MAX_LINKS_PER_REQUEST", tydl_core::DEFAULT_MAX_LINKS)
                .clamp(1, 100),
            max_playlist_items: env_usize("TYDL_MAX_PLAYLIST_ITEMS", 30).clamp(1, 200),
            max_total_items_per_job: env_usize("TYDL_MAX_TOTAL_ITEMS_PER_JOB", 50).clamp(1, 200),
            max_source_filesize_bytes: max_source_mb.saturating_mul(1_000_000),
            job_timeout_seconds: env_u64("TYDL_JOB_TIMEOUT_SECONDS", 1800).clamp(60, 14_400),
            item_timeout_seconds: env_u64("TYDL_ITEM_TIMEOUT_SECONDS", 600).clamp(30, 3_600),
            max_disk_usage_bytes: max_disk_usage_mb.saturating_mul(1_000_000),
            rate_limit_per_minute: env_u32("TYDL_RATE_LIMIT_PER_MINUTE", 12).clamp(1, 300),
            retention_minutes,
            max_retention_minutes,
            cleanup_interval_seconds: env_u64("TYDL_CLEANUP_INTERVAL_SECONDS", 60).clamp(10, 3_600),
            max_sse_connections: env_usize("TYDL_MAX_SSE_CONNECTIONS", 64).clamp(4, 512),
            max_downloads_per_job: env_usize("TYDL_MAX_DOWNLOADS_PER_JOB", 4).clamp(1, 32),
            trusted_proxies,
            ytdlp_bin: env_string("TYDL_YTDLP_BIN", "yt-dlp"),
            ffmpeg_bin: env_string("TYDL_FFMPEG_BIN", "ffmpeg"),
            ffprobe_bin: env_string("TYDL_FFPROBE_BIN", "ffprobe"),
            enable_gpu: env_bool("TYDL_ENABLE_GPU", true),
            prefer_invidious: env_bool("TYDL_PREFER_INVIDIOUS", true),
            invidious_internal_url,
            invidious_public_url,
            invidious_timeout_seconds: env_u64("TYDL_INVIDIOUS_TIMEOUT_SECONDS", 6).clamp(1, 30),
        })
    }

    /// Directory where per-job subdirectories live.
    #[must_use]
    pub fn jobs_dir(&self) -> PathBuf {
        self.data_dir.join("jobs")
    }

    /// SQLite database file path.
    #[must_use]
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("tydl.sqlite3")
    }

    /// Writable cache directory for yt-dlp (keeps container root filesystem read-only).
    #[must_use]
    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache")
    }
}

fn env_string(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

fn env_opt_string(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
}

fn env_positive_usize(key: &str, default: usize, max: usize) -> usize {
    parse_positive_usize_value(env::var(key).ok().as_deref(), key, default, max)
}

fn parse_positive_usize_value(
    raw: Option<&str>,
    key: &str,
    default: usize,
    max: usize,
) -> usize {
    let Some(raw) = raw else {
        return default;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    match trimmed.parse::<usize>() {
        Ok(0) => {
            tracing::warn!(
                var = key,
                default,
                "concurrency limit must be >= 1; falling back to default"
            );
            default
        }
        Ok(n) if n > max => {
            tracing::warn!(
                var = key,
                clamped = max,
                "concurrency limit exceeds safety ceiling; clamping"
            );
            max
        }
        Ok(n) => n,
        Err(_) => {
            tracing::warn!(
                var = key,
                default,
                "invalid positive integer environment variable; falling back to default"
            );
            default
        }
    }
}

fn env_usize(key: &str, default: usize) -> usize {
    parse_env(key, default)
}

fn env_u64(key: &str, default: u64) -> u64 {
    parse_env(key, default)
}

fn env_i64(key: &str, default: i64) -> i64 {
    parse_env(key, default)
}

fn env_u32(key: &str, default: u32) -> u32 {
    parse_env(key, default)
}

fn parse_env<T: std::str::FromStr>(key: &str, default: T) -> T {
    match env::var(key) {
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return default;
            }
            trimmed.parse::<T>().unwrap_or_else(|_| {
                tracing::warn!(var = key, "invalid numeric environment variable; using default");
                default
            })
        }
        Err(_) => default,
    }
}

fn env_bool(key: &str, default: bool) -> bool {
    match env::var(key)
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        _ => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_env_validation_handles_missing_invalid_zero_negative_and_ceiling() {
        assert_eq!(parse_positive_usize_value(None, "MAX_PARALLEL_DOWNLOADS", 10, 64), 10);
        assert_eq!(parse_positive_usize_value(Some(""), "MAX_PARALLEL_DOWNLOADS", 10, 64), 10);
        assert_eq!(parse_positive_usize_value(Some("  "), "MAX_PARALLEL_GPU_ENCODINGS", 4, 32), 4);
        assert_eq!(parse_positive_usize_value(Some("0"), "MAX_PARALLEL_GPU_ENCODINGS", 4, 32), 4);
        assert_eq!(parse_positive_usize_value(Some("+0"), "MAX_PARALLEL_GPU_ENCODINGS", 4, 32), 4);
        assert_eq!(parse_positive_usize_value(Some("-3"), "MAX_PARALLEL_CPU_ENCODINGS", 3, 32), 3);
        assert_eq!(parse_positive_usize_value(Some("abc"), "MAX_PARALLEL_CPU_ENCODINGS", 3, 32), 3);
        assert_eq!(parse_positive_usize_value(Some("12.5"), "MAX_PARALLEL_DOWNLOADS", 10, 64), 10);
        assert_eq!(parse_positive_usize_value(Some("10x"), "MAX_PARALLEL_DOWNLOADS", 10, 64), 10);
        assert_eq!(
            parse_positive_usize_value(
                Some("99999999999999999999999999999999"),
                "MAX_PARALLEL_DOWNLOADS",
                10,
                64
            ),
            10
        );
        assert_eq!(parse_positive_usize_value(Some(" 12 "), "MAX_PARALLEL_DOWNLOADS", 10, 64), 12);
        assert_eq!(parse_positive_usize_value(Some("1"), "MAX_PARALLEL_DOWNLOADS", 10, 64), 1);
        assert_eq!(parse_positive_usize_value(Some("64"), "MAX_PARALLEL_DOWNLOADS", 10, 64), 64);
        assert_eq!(parse_positive_usize_value(Some("65"), "MAX_PARALLEL_DOWNLOADS", 10, 64), 64);
        assert_eq!(parse_positive_usize_value(Some("32"), "MAX_PARALLEL_CPU_ENCODINGS", 3, 32), 32);
        assert_eq!(parse_positive_usize_value(Some("33"), "MAX_PARALLEL_CPU_ENCODINGS", 3, 32), 32);
    }
}
