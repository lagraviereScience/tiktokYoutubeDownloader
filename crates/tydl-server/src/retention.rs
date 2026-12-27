//! Background retention and cleanup worker.
//!
//! Default retention is 60 minutes. Active HTTP download streams repeatedly extend
//! the job's retention deadline by +60 minutes up to a hard absolute TTL ceiling
//! (`created_at + max_retention_minutes`) so slow-drip clients cannot pin disk forever.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use tokio_util::sync::CancellationToken;

use crate::state::AppState;

/// Run one immediate startup sweep then loop every `cleanup_interval_seconds`.
pub async fn run_cleanup_worker(state: AppState, shutdown: CancellationToken) {
    sweep_once(&state).await;

    let interval = Duration::from_secs(state.config.cleanup_interval_seconds);
    let mut ticker = tokio::time::interval(interval);
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                tracing::info!("retention worker shutting down");
                break;
            }
            _ = ticker.tick() => {
                sweep_once(&state).await;
            }
        }
    }
}

/// Extend expiry for actively streaming jobs (capped at absolute TTL), then delete expired & orphan dirs.
pub async fn sweep_once(state: &AppState) {
    let now = Utc::now();
    state.prune_expired_direct_urls(now);

    // 1. Repeatedly extend retention deadline by +retention_minutes for active streams,
    //    capped at created_at + max_retention_minutes to prevent indefinite disk pinning.
    let active_ids = state.active_download_job_ids();
    for job_id in &active_ids {
        if let Ok(Some(job)) = state.db.get_job(job_id) {
            let max_allowed = job.created_at + ChronoDuration::minutes(state.config.max_retention_minutes);
            let extended = now + ChronoDuration::minutes(state.config.retention_minutes);
            let target = extended.min(max_allowed);
            if target > job.expires_at {
                if let Err(e) = state.db.set_expiry(job_id, target) {
                    tracing::warn!(job_id = %job_id, error = %e, "failed extending active download retention");
                }
            }
        }
    }

    // 2. Delete expired jobs that have no active download streams (re-checked before DB delete).
    match state.db.list_expired_job_ids(now) {
        Ok(expired) => {
            for job_id in expired {
                if state.has_active_downloads(&job_id) || state.has_cancel_token(&job_id) {
                    continue;
                }
                let job_dir = state.config.jobs_dir().join(&job_id);
                if let Err(e) = remove_dir_if_exists(&job_dir).await {
                    tracing::warn!(job_id = %job_id, error = %e, "failed removing expired job directory");
                    continue;
                }
                if state.has_active_downloads(&job_id) || state.has_cancel_token(&job_id) {
                    continue;
                }
                state.clear_cancel_token(&job_id);
                state.remove_event_channel(&job_id);
                state.remove_direct_url(&job_id);
                if let Err(e) = state.db.delete_job(&job_id) {
                    tracing::warn!(job_id = %job_id, error = %e, "failed deleting expired job record");
                } else {
                    tracing::info!(job_id = %job_id, "removed expired job");
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "failed listing expired jobs; skipping deletion pass");
            return;
        }
    }

    // 3. Remove orphaned directories under jobs_dir. CRITICAL: abort immediately on DB error
    //    so a transient SQLite failure can NEVER wipe live job directories!
    let known_ids: HashSet<String> = match state.db.list_all_job_ids() {
        Ok(ids) => ids.into_iter().collect(),
        Err(e) => {
            tracing::error!(error = %e, "failed listing known job IDs; aborting orphan sweep for safety");
            return;
        }
    };

    let jobs_dir = state.config.jobs_dir();
    if let Ok(mut entries) = tokio::fs::read_dir(&jobs_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if known_ids.contains(&name) || state.has_active_downloads(&name) {
                continue;
            }
            let Ok(ft) = entry.file_type().await else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if let Err(e) = remove_dir_if_exists(&entry.path()).await {
                    tracing::warn!(orphan = %name, error = %e, "failed removing orphaned directory");
                } else {
                    tracing::info!(orphan = %name, "removed orphaned job directory");
                }
            }
        }
    }
}

/// Compute total bytes used inside `dir` (best-effort, non-recursive symlink safe).
pub fn directory_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            total = total.saturating_add(directory_size_bytes(&entry.path()));
        } else if ft.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

async fn remove_dir_if_exists(path: &Path) -> std::io::Result<()> {
    if tokio::fs::symlink_metadata(path).await.is_ok() {
        tokio::fs::remove_dir_all(path).await?;
    }
    Ok(())
}
