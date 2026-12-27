//! Shared application state, concurrency limits, cancellation registry, and active stream guards.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use tokio::sync::{broadcast, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use tydl_core::ValidatedLink;

use crate::capabilities::MediaCapabilities;
use crate::config::AppConfig;
use crate::db::{Database, JobRecord};
use crate::invidious::InvidiousClient;
use crate::scheduler::Scheduler;
use crate::security::RateLimiter;

/// Short-lived direct media URL entry stored strictly in memory (never written to SQLite or logs).
#[derive(Clone)]
pub struct DirectMediaEntry {
    pub url: String,
    pub expires_at: DateTime<Utc>,
    pub source_link: ValidatedLink,
}

impl std::fmt::Debug for DirectMediaEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectMediaEntry")
            .field("url", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Shared state injected into Axum handlers and background workers.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub db: Database,
    pub invidious: InvidiousClient,
    pub capabilities: Arc<RwLock<MediaCapabilities>>,
    pub job_semaphore: Arc<Semaphore>,
    pub queue_semaphore: Arc<Semaphore>,
    pub scheduler: Scheduler,
    pub sse_semaphore: Arc<Semaphore>,
    pub rate_limiter: Arc<RateLimiter>,
    pub cancel_tokens: Arc<Mutex<HashMap<String, (CancellationToken, Arc<AtomicBool>)>>>,
    pub event_channels: Arc<Mutex<HashMap<String, broadcast::Sender<JobRecord>>>>,
    pub active_downloads: Arc<Mutex<HashMap<String, usize>>>,
    pub direct_urls: Arc<Mutex<HashMap<String, DirectMediaEntry>>>,
}

impl AppState {
    /// Construct initial application state.
    pub fn new(config: AppConfig, db: Database, capabilities: MediaCapabilities) -> Self {
        let max_jobs = config.max_concurrent_jobs;
        let max_queued = config.max_queued_jobs.saturating_add(max_jobs);
        let scheduler = Scheduler::new(
            config.max_parallel_downloads,
            config.max_parallel_gpu_encodings,
            config.max_parallel_cpu_encodings,
        );
        let max_sse = config.max_sse_connections;
        let rate = config.rate_limit_per_minute;
        let invidious = InvidiousClient::new(&config);

        Self {
            config: Arc::new(config),
            db,
            invidious,
            capabilities: Arc::new(RwLock::new(capabilities)),
            job_semaphore: Arc::new(Semaphore::new(max_jobs)),
            queue_semaphore: Arc::new(Semaphore::new(max_queued)),
            scheduler,
            sse_semaphore: Arc::new(Semaphore::new(max_sse)),
            rate_limiter: Arc::new(RateLimiter::per_minute(rate)),
            cancel_tokens: Arc::new(Mutex::new(HashMap::new())),
            event_channels: Arc::new(Mutex::new(HashMap::new())),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            direct_urls: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Store a validated direct media URL strictly in memory for short-lived redirects.
    pub fn store_direct_url(&self, job_id: &str, entry: DirectMediaEntry) {
        let mut map = lock_unpoison(&self.direct_urls, "direct_urls");
        map.insert(job_id.to_owned(), entry);
    }

    /// Retrieve an unexpired direct media URL if still valid.
    #[must_use]
    pub fn get_direct_url(&self, job_id: &str, now: DateTime<Utc>) -> Option<DirectMediaEntry> {
        let map = lock_unpoison(&self.direct_urls, "direct_urls");
        map.get(job_id)
            .filter(|e| e.expires_at > now)
            .cloned()
    }

    /// Atomically consume a direct-download entry to launch a single-shot server-side fallback.
    /// Returns `Some(source_link)` only once so repeated clicks never spawn duplicate downloads.
    pub fn take_direct_for_fallback(&self, job_id: &str) -> Option<ValidatedLink> {
        let mut map = lock_unpoison(&self.direct_urls, "direct_urls");
        map.remove(job_id).map(|entry| entry.source_link)
    }

    /// Return whether `job_id` currently has an active in-flight worker cancel token.
    #[must_use]
    pub fn has_cancel_token(&self, job_id: &str) -> bool {
        let map = lock_unpoison(&self.cancel_tokens, "cancel_tokens");
        map.contains_key(job_id)
    }

    /// Remove any stored direct media URL for `job_id`.
    pub fn remove_direct_url(&self, job_id: &str) {
        let mut map = lock_unpoison(&self.direct_urls, "direct_urls");
        map.remove(job_id);
    }

    /// Drop expired in-memory direct media URLs so signed URLs are not retained past TTL.
    pub fn prune_expired_direct_urls(&self, now: DateTime<Utc>) {
        let mut map = lock_unpoison(&self.direct_urls, "direct_urls");
        map.retain(|_, entry| entry.expires_at > now);
    }

    /// Register and return a cancellation token + atomic flag (for blocking ZIP tasks).
    pub fn register_cancel_token(&self, job_id: &str) -> (CancellationToken, Arc<AtomicBool>) {
        let token = CancellationToken::new();
        let flag = Arc::new(AtomicBool::new(false));
        let mut map = lock_unpoison(&self.cancel_tokens, "cancel_tokens");
        map.insert(job_id.to_owned(), (token.clone(), flag.clone()));
        (token, flag)
    }

    /// Trigger cancellation for an active job, returning `true` if a token existed.
    pub fn cancel_job(&self, job_id: &str) -> bool {
        let map = lock_unpoison(&self.cancel_tokens, "cancel_tokens");
        if let Some((token, flag)) = map.get(job_id) {
            flag.store(true, Ordering::Relaxed);
            token.cancel();
            true
        } else {
            false
        }
    }

    /// Cancel all active jobs during graceful server shutdown.
    pub fn cancel_all_jobs(&self) {
        let map = lock_unpoison(&self.cancel_tokens, "cancel_tokens");
        for (token, flag) in map.values() {
            flag.store(true, Ordering::Relaxed);
            token.cancel();
        }
    }

    /// Remove a finished job's cancellation token.
    pub fn clear_cancel_token(&self, job_id: &str) {
        let mut map = lock_unpoison(&self.cancel_tokens, "cancel_tokens");
        map.remove(job_id);
    }

    /// Subscribe to live job snapshots for SSE clients.
    pub fn subscribe_job(&self, job_id: &str) -> broadcast::Receiver<JobRecord> {
        let mut map = lock_unpoison(&self.event_channels, "event_channels");
        if let Some(tx) = map.get(job_id) {
            return tx.subscribe();
        }
        let (tx, rx) = broadcast::channel(64);
        map.insert(job_id.to_owned(), tx);
        rx
    }

    /// Persist a job snapshot and broadcast it to connected SSE subscribers.
    pub fn publish_job(&self, job: &JobRecord) {
        if let Err(e) = self.db.save_job_snapshot(job) {
            tracing::warn!(job_id = %job.id, error = %e, "failed to persist job snapshot");
        }
        let tx = {
            let map = lock_unpoison(&self.event_channels, "event_channels");
            map.get(&job.id).cloned()
        };
        if let Some(sender) = tx {
            let _ = sender.send(job.clone());
        }
    }

    /// Drop unused SSE channel on job cleanup.
    pub fn remove_event_channel(&self, job_id: &str) {
        let mut map = lock_unpoison(&self.event_channels, "event_channels");
        map.remove(job_id);
    }

    /// Reserve an active HTTP download slot (bounded by `max_downloads_per_job`).
    /// Returns `None` if too many concurrent downloads are already open for this job.
    pub fn try_track_download(&self, job_id: &str) -> Option<DownloadStreamGuard> {
        let mut map = lock_unpoison(&self.active_downloads, "active_downloads");
        let count = map.entry(job_id.to_owned()).or_insert(0);
        if *count >= self.config.max_downloads_per_job {
            return None;
        }
        *count += 1;
        Some(DownloadStreamGuard {
            job_id: job_id.to_owned(),
            active: self.active_downloads.clone(),
        })
    }

    /// Return whether any download stream is currently active for `job_id`.
    #[must_use]
    pub fn has_active_downloads(&self, job_id: &str) -> bool {
        let map = lock_unpoison(&self.active_downloads, "active_downloads");
        map.get(job_id).copied().unwrap_or(0) > 0
    }

    /// Return IDs of all jobs with at least one active download stream.
    #[must_use]
    pub fn active_download_job_ids(&self) -> Vec<String> {
        let map = lock_unpoison(&self.active_downloads, "active_downloads");
        map.iter()
            .filter_map(|(id, &count)| (count > 0).then(|| id.clone()))
            .collect()
    }
}

/// Non-blocking RAII guard tracking an active response stream; drops cleanly on finish or disconnect.
pub struct DownloadStreamGuard {
    job_id: String,
    active: Arc<Mutex<HashMap<String, usize>>>,
}

impl Drop for DownloadStreamGuard {
    fn drop(&mut self) {
        let mut map = lock_unpoison(&self.active, "active_downloads");
        if let Some(count) = map.get_mut(&self.job_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&self.job_id);
            }
        }
    }
}

pub(crate) fn lock_unpoison<'a, T>(m: &'a Mutex<T>, name: &str) -> std::sync::MutexGuard<'a, T> {
    match m.lock() {
        Ok(g) => g,
        Err(poisoned) => {
            tracing::error!(mutex = name, "mutex poisoned; recovering inner state");
            poisoned.into_inner()
        }
    }
}
