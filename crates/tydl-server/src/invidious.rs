//! Resilient optional Invidious API client (internal Docker DNS -> public HTTPS fallback).
//! Fails closed on client construction error, caps response body size, caches health checks,
//! and validates returned YouTube video IDs strictly.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tydl_core::is_valid_yt_id;

use crate::config::AppConfig;

const MAX_INVIDIOUS_BODY_BYTES: usize = 2 * 1024 * 1024;
const HEALTH_CACHE_TTL: Duration = Duration::from_secs(30);

/// Current cached health status of the configured Invidious instance.
#[derive(Debug, Clone, Serialize)]
pub struct InvidiousStatus {
    pub enabled: bool,
    pub reachable: bool,
    pub detail: String,
}

/// Minimal metadata resolved from Invidious `/api/v1/videos/:id`.
#[derive(Debug, Clone, Deserialize)]
pub struct InvidiousVideoMeta {
    pub title: String,
    #[serde(rename = "lengthSeconds")]
    pub length_seconds: Option<f64>,
}

/// Minimal playlist response from Invidious `/api/v1/playlists/:id`.
#[derive(Debug, Clone, Deserialize)]
pub struct InvidiousPlaylistMeta {
    #[serde(default)]
    pub videos: Vec<InvidiousPlaylistEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InvidiousPlaylistEntry {
    #[serde(rename = "videoId")]
    pub video_id: String,
    pub title: String,
    #[serde(rename = "lengthSeconds")]
    pub length_seconds: Option<f64>,
}

/// Client wrapping optional internal & public Invidious endpoints.
#[derive(Clone)]
pub struct InvidiousClient {
    enabled: bool,
    internal_url: Option<String>,
    public_url: Option<String>,
    http: Option<Client>,
    health_cache: std::sync::Arc<Mutex<Option<(Instant, InvidiousStatus)>>>,
}

impl InvidiousClient {
    /// Construct a new fail-closed Invidious client.
    pub fn new(config: &AppConfig) -> Self {
        let http = match Client::builder()
            .timeout(Duration::from_secs(config.invidious_timeout_seconds))
            .redirect(reqwest::redirect::Policy::none())
            .build()
        {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::error!(error = %e, "failed to build Invidious HTTP client; disabling Invidious");
                None
            }
        };

        let enabled = http.is_some()
            && config.prefer_invidious
            && (config.invidious_internal_url.is_some() || config.invidious_public_url.is_some());

        Self {
            enabled,
            internal_url: config.invidious_internal_url.clone(),
            public_url: config.invidious_public_url.clone(),
            http,
            health_cache: std::sync::Arc::new(Mutex::new(None)),
        }
    }

    fn base_urls(&self) -> Vec<&str> {
        let mut urls = Vec::with_capacity(2);
        if let Some(ref u) = self.internal_url {
            urls.push(u.as_str());
        }
        if let Some(ref u) = self.public_url {
            urls.push(u.as_str());
        }
        urls
    }

    /// Return cached health status (refreshed at most once per 30 seconds).
    pub async fn check_health(&self) -> InvidiousStatus {
        if !self.enabled {
            return InvidiousStatus {
                enabled: false,
                reachable: false,
                detail: "Disabled; using yt-dlp directly".to_owned(),
            };
        }

        if let Ok(cache) = self.health_cache.lock() {
            if let Some((checked_at, ref status)) = *cache {
                if checked_at.elapsed() < HEALTH_CACHE_TTL {
                    return status.clone();
                }
            }
        }

        let fresh = self.probe_health_uncached().await;
        if let Ok(mut cache) = self.health_cache.lock() {
            *cache = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }

    async fn probe_health_uncached(&self) -> InvidiousStatus {
        for base in self.base_urls() {
            let endpoint = format!("{base}/api/v1/stats");
            if let Some(body) = self.get_limited_bytes(&endpoint).await {
                if !body.is_empty() && serde_json::from_slice::<serde_json::Value>(&body).is_ok() {
                    return InvidiousStatus {
                        enabled: true,
                        reachable: true,
                        detail: "Reachable (yt-dlp fallback active)".to_owned(),
                    };
                }
            }
        }

        InvidiousStatus {
            enabled: true,
            reachable: false,
            detail: "Unavailable; using yt-dlp fallback".to_owned(),
        }
    }

    /// Attempt to fetch video metadata from Invidious; returns `None` on any error or empty body.
    pub async fn fetch_video_meta(&self, video_id: &str) -> Option<InvidiousVideoMeta> {
        if !self.enabled || !is_valid_yt_id(video_id) {
            return None;
        }
        for base in self.base_urls() {
            let endpoint = format!("{base}/api/v1/videos/{video_id}");
            let Some(bytes) = self.get_limited_bytes(&endpoint).await else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            if let Ok(meta) = serde_json::from_slice::<InvidiousVideoMeta>(&bytes) {
                if !meta.title.trim().is_empty() {
                    return Some(meta);
                }
            }
        }
        None
    }

    /// Attempt to enumerate a YouTube playlist via Invidious; filters out invalid video IDs.
    pub async fn fetch_playlist(&self, playlist_id: &str) -> Option<InvidiousPlaylistMeta> {
        if !self.enabled || !is_safe_playlist_id(playlist_id) {
            return None;
        }
        for base in self.base_urls() {
            let endpoint = format!("{base}/api/v1/playlists/{playlist_id}");
            let Some(bytes) = self.get_limited_bytes(&endpoint).await else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            if let Ok(mut meta) = serde_json::from_slice::<InvidiousPlaylistMeta>(&bytes) {
                meta.videos.retain(|v| is_valid_yt_id(&v.video_id) && !v.title.trim().is_empty());
                if !meta.videos.is_empty() {
                    return Some(meta);
                }
            }
        }
        None
    }

    async fn get_limited_bytes(&self, endpoint: &str) -> Option<Vec<u8>> {
        let client = self.http.as_ref()?;
        let resp = client.get(endpoint).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        if let Some(len) = resp.content_length() {
            if len > MAX_INVIDIOUS_BODY_BYTES as u64 {
                tracing::warn!("Invidious response exceeded max allowed size");
                return None;
            }
        }
        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.ok()?;
            if buf.len().saturating_add(chunk.len()) > MAX_INVIDIOUS_BODY_BYTES {
                tracing::warn!("Invidious response stream exceeded max allowed size");
                return None;
            }
            buf.extend_from_slice(&chunk);
        }
        Some(buf)
    }
}

fn is_safe_playlist_id(id: &str) -> bool {
    (2..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
