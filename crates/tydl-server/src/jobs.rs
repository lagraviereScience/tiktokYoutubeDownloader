//! Asynchronous job orchestrator coordinating URL resolution, Invidious/yt-dlp,
//! global concurrency-bounded parallel downloads and FFmpeg encodes, strict size
//! verification, ZIP packaging, and cooperative cancellation/timeout cleanup.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Utc};
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tydl_core::{
    sanitize_mp4_filename, unique_media_filename, unique_mp4_filename, AudioFormat, AudioStrategy,
    EncoderKind, ItemStatus, JobStage, LinkKind, Platform, QualityPreset, ValidatedLink,
};
use uuid::Uuid;

use crate::db::{JobItemRecord, JobRecord};
use crate::ffmpeg::{
    can_direct_deliver_mp4, extract_audio_only, probe_media, transcode_to_mp4, TranscodeRequest,
};
use crate::retention::directory_size_bytes;
use crate::state::{lock_unpoison, AppState, DirectMediaEntry};
use crate::ytdlp::{download_audio, download_video, extract_direct_mp4_url, resolve_url};
use crate::zip_pkg::create_mp4_zip;

const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(350);
const MAX_TOTAL_RESOLVE_DURATION: Duration = Duration::from_secs(180);

/// Create a queued job record (bounded by `queue_semaphore`) and spawn its worker task.
#[allow(clippy::too_many_arguments)]
pub fn spawn_job(
    state: AppState,
    links: Vec<ValidatedLink>,
    quality: QualityPreset,
    max_size_mb: Option<f64>,
    audio_only: bool,
    audio_format: AudioFormat,
    prefer_direct: bool,
    warnings: Vec<String>,
    force_zip: bool,
    queue_permit: OwnedSemaphorePermit,
) -> Result<JobRecord, String> {
    let job_id = Uuid::new_v4().to_string();
    let token = crate::security::generate_token();
    let now = Utc::now();
    let expires_at = now + ChronoDuration::minutes(state.config.retention_minutes);

    let record = JobRecord {
        id: job_id.clone(),
        token,
        stage: JobStage::Queued,
        quality,
        max_size_mb,
        audio_only,
        audio_format,
        total_items: 0,
        completed_items: 0,
        failed_items: 0,
        active_items: 0,
        current_title: None,
        overall_progress: None,
        encoder_mode: None,
        output_filename: None,
        output_kind: None,
        output_size_bytes: None,
        warnings,
        error: None,
        created_at: now,
        updated_at: now,
        expires_at,
        items: Vec::new(),
    };

    // Register cancel token BEFORE insert_job to avoid cancel races.
    let (cancel, cancel_flag) = state.register_cancel_token(&job_id);
    if let Err(e) = state.db.insert_job(&record) {
        state.clear_cancel_token(&job_id);
        return Err(e);
    }

    let mut job_state = record.clone();

    tokio::spawn(async move {
        let _queue_permit = queue_permit;
        let timed_out = Arc::new(AtomicBool::new(false));
        let timer_cancel = cancel.clone();
        let timer_flag = cancel_flag.clone();
        let timer_timed_out = timed_out.clone();
        let total_timeout = Duration::from_secs(state.config.job_timeout_seconds);

        // Cooperative timeout: cancel token triggers graceful process-group termination
        // and clean item_work/job_dir removal instead of aborting futures mid-cleanup.
        let timeout_handle = tokio::spawn(async move {
            tokio::select! {
                _ = timer_cancel.cancelled() => {}
                _ = tokio::time::sleep(total_timeout) => {
                    timer_timed_out.store(true, Ordering::Relaxed);
                    timer_flag.store(true, Ordering::Relaxed);
                    timer_cancel.cancel();
                }
            }
        });

        execute_job(
            &state,
            &mut job_state,
            links,
            prefer_direct,
            force_zip,
            &cancel,
            &cancel_flag,
            &timed_out,
        )
        .await;

        timeout_handle.abort();
        state.clear_cancel_token(&job_state.id);
    });

    Ok(record)
}

/// Transition an existing `direct_ready` job into the server-side download pipeline
/// without creating a duplicate job record.
pub fn spawn_server_fallback(
    state: AppState,
    mut job_state: JobRecord,
    link: ValidatedLink,
    queue_permit: OwnedSemaphorePermit,
) -> Result<(), String> {
    let job_id = job_state.id.clone();
    job_state.stage = JobStage::Queued;
    job_state.encoder_mode = None;
    job_state.output_kind = None;
    job_state.output_filename = None;
    job_state.output_size_bytes = None;
    job_state.error = None;
    job_state.warnings.push(
        "Direct browser link failed or expired; switched automatically to server download."
            .to_owned(),
    );
    job_state.expires_at = Utc::now() + ChronoDuration::minutes(state.config.retention_minutes);
    job_state.updated_at = Utc::now();
    // Register cancel token BEFORE publishing so cancellation and retention sweeps cannot race.
    let (cancel, cancel_flag) = state.register_cancel_token(&job_id);
    state.publish_job(&job_state);
    tokio::spawn(async move {
        let _queue_permit = queue_permit;
        let timed_out = Arc::new(AtomicBool::new(false));
        let timer_cancel = cancel.clone();
        let timer_flag = cancel_flag.clone();
        let timer_timed_out = timed_out.clone();
        let total_timeout = Duration::from_secs(state.config.job_timeout_seconds);
        let timeout_handle = tokio::spawn(async move {
            tokio::select! {
                _ = timer_cancel.cancelled() => {}
                _ = tokio::time::sleep(total_timeout) => {
                    timer_timed_out.store(true, Ordering::Relaxed);
                    timer_flag.store(true, Ordering::Relaxed);
                    timer_cancel.cancel();
                }
            }
        });

        execute_job(
            &state,
            &mut job_state,
            vec![link],
            false,
            false,
            &cancel,
            &cancel_flag,
            &timed_out,
        )
        .await;

        timeout_handle.abort();
        state.clear_cancel_token(&job_state.id);
    });

    Ok(())
}

/// Thread-safe, strictly monotonic snapshot publisher for concurrent item workers.
struct SharedJob {
    record: Mutex<JobRecord>,
    used_filenames: Mutex<HashSet<String>>,
    publish_mu: Mutex<()>,
    dirty: Mutex<bool>,
    last_emit: Mutex<Instant>,
}

impl SharedJob {
    fn new(record: JobRecord) -> Self {
        Self {
            record: Mutex::new(record),
            used_filenames: Mutex::new(HashSet::new()),
            publish_mu: Mutex::new(()),
            dirty: Mutex::new(false),
            last_emit: Mutex::new(Instant::now() - Duration::from_secs(1)),
        }
    }

    fn allocate_unique_filename(&self, title: &str, fallback_id: &str, ext: &str) -> String {
        let mut used = lock_unpoison(&self.used_filenames, "shared_job.used_filenames");
        unique_media_filename(title, fallback_id, ext, &mut used)
    }

    fn update_and_publish<F>(&self, state: &AppState, force_publish: bool, mutate: F)
    where
        F: FnOnce(&mut JobRecord),
    {
        let should_publish = {
            let mut job = lock_unpoison(&self.record, "shared_job.record");
            mutate(&mut job);
            recompute_job_summary(&mut job);
            job.updated_at = Utc::now();

            let mut ts = lock_unpoison(&self.last_emit, "shared_job.last_emit");
            if force_publish || ts.elapsed() >= PROGRESS_EMIT_INTERVAL {
                *ts = Instant::now();
                *lock_unpoison(&self.dirty, "shared_job.dirty") = true;
                true
            } else {
                false
            }
        };

        if !should_publish {
            return;
        }

        // Serialize persistence/broadcasts per job so older snapshots can never overwrite newer ones.
        let _pub_guard = lock_unpoison(&self.publish_mu, "shared_job.publish_mu");
        let snap = {
            let mut dirty = lock_unpoison(&self.dirty, "shared_job.dirty");
            if !*dirty {
                return;
            }
            *dirty = false;
            lock_unpoison(&self.record, "shared_job.record").clone()
        };
        state.publish_job(&snap);
    }

    fn into_record(self) -> JobRecord {
        match self.record.into_inner() {
            Ok(r) => r,
            Err(p) => p.into_inner(),
        }
    }
}

enum ItemOutcome {
    Ready {
        position: usize,
        filename: String,
        path: PathBuf,
        encoder: EncoderKind,
    },
    Failed {
        encoder: Option<EncoderKind>,
    },
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
async fn execute_job(
    state: &AppState,
    job: &mut JobRecord,
    links: Vec<ValidatedLink>,
    prefer_direct: bool,
    force_zip: bool,
    cancel: &CancellationToken,
    cancel_flag: &Arc<AtomicBool>,
    timed_out: &Arc<AtomicBool>,
) {
    let _job_permit = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            mark_stopped(state, job, timed_out.load(Ordering::Relaxed));
            return;
        }
        res = state.job_semaphore.acquire() => match res {
            Ok(p) => p,
            Err(_) => {
                mark_failed(state, job, "Job queue is shutting down.");
                return;
            }
        }
    };

    // Fast path: attempt browser-direct MP4 URL extraction for single Basic-mode videos
    // (gated by `_job_permit` so Node-backed extractors stay bounded; never consumes
    // server-side download, GPU encoding, or CPU encoding slots).
    let direct_eligible = prefer_direct
        && !job.audio_only
        && !force_zip
        && job.quality == QualityPreset::Original
        && job.max_size_mb.is_none()
        && links.len() == 1
        && links[0].kind == LinkKind::Video
        && links[0].playlist_id.is_none();

    if direct_eligible {
        job.stage = JobStage::ExtractingDirectUrl;
        job.current_title = Some("Checking direct media URL".to_owned());
        job.updated_at = Utc::now();
        state.publish_job(job);

        let link = &links[0];
        let direct_timeout = Duration::from_secs(20);
        match extract_direct_mp4_url(
            &state.config.ytdlp_bin,
            &state.config.cache_dir(),
            &link.canonical_url,
            direct_timeout,
            cancel,
        )
        .await
        {
            Ok(direct) => {
                let filename = sanitize_mp4_filename(&direct.title, &direct.id);
                let now = Utc::now();
                let exp = direct.expires_at;
                state.store_direct_url(
                    &job.id,
                    DirectMediaEntry {
                        url: direct.media_url,
                        expires_at: exp,
                        source_link: link.clone(),
                    },
                );
                job.stage = JobStage::DirectReady;
                job.encoder_mode = Some("browser_direct".to_owned());
                job.output_kind = Some("direct".to_owned());
                job.output_filename = Some(filename);
                job.output_size_bytes = direct.file_size_bytes;
                job.total_items = 1;
                job.completed_items = 1;
                job.active_items = 0;
                job.overall_progress = Some(100.0);
                job.current_title = Some(direct.title);
                job.expires_at = exp;
                job.updated_at = now;
                tracing::info!(job_id = %job.id, "prepared browser-direct MP4 redirect (zero server media transfer)");
                state.publish_job(job);
                return;
            }
            Err(e) if e == "Cancelled" => {
                mark_stopped(state, job, timed_out.load(Ordering::Relaxed));
                return;
            }
            Err(reason) => {
                tracing::info!(job_id = %job.id, reason = %reason, "direct browser link unavailable; falling back to server download");
                job.warnings.push(format!(
                    "Direct browser link unavailable ({reason}); downloading via server instead."
                ));
            }
        }
    }

    let job_dir = state.config.jobs_dir().join(&job.id);
    let out_dir = job_dir.join("output");
    let work_dir = job_dir.join("work");
    if let Err(e) = tokio::fs::create_dir_all(&out_dir).await {
        tracing::error!(job_id = %job.id, error = %e, "failed creating output dir");
        mark_failed(state, job, "Unable to initialize job storage.");
        return;
    }
    if let Err(e) = tokio::fs::create_dir_all(&work_dir).await {
        tracing::error!(job_id = %job.id, error = %e, "failed creating work dir");
        cleanup_job_dir(&job_dir).await;
        mark_failed(state, job, "Unable to initialize job working directory.");
        return;
    }

    let Some(expanded) = resolve_all_links(state, job, &links, cancel).await else {
        cleanup_job_dir(&job_dir).await;
        if cancel.is_cancelled() {
            mark_stopped(state, job, timed_out.load(Ordering::Relaxed));
        } else {
            mark_failed(
                state,
                job,
                "No downloadable videos could be resolved from the provided link(s).",
            );
        }
        return;
    };

    initialize_job_items(state, job, expanded);

    let nvenc_available = state.capabilities.read().await.nvenc_available;
    let item_timeout = Duration::from_secs(state.config.item_timeout_seconds);
    let shared = Arc::new(SharedJob::new(job.clone()));

    let (join_set, task_map) = spawn_item_tasks(
        state,
        &shared,
        job,
        &out_dir,
        &work_dir,
        nvenc_available,
        item_timeout,
        cancel,
    );

    let summary = collect_item_outcomes(state, &shared, join_set, task_map).await;

    *job = match Arc::try_unwrap(shared) {
        Ok(s) => s.into_record(),
        Err(arc) => lock_unpoison(&arc.record, "shared_job.record").clone(),
    };

    if let Err(e) = tokio::fs::remove_dir_all(&work_dir).await {
        tracing::warn!(job_id = %job.id, error = %e, "failed removing job work directory");
    }

    if summary.was_cancelled || cancel.is_cancelled() {
        cancel_incomplete_items(job);
        cleanup_job_dir(&job_dir).await;
        mark_stopped(state, job, timed_out.load(Ordering::Relaxed));
        return;
    }

    finalize_job_output(
        state,
        job,
        summary,
        force_zip,
        &job_dir,
        &out_dir,
        cancel_flag,
        timed_out,
    )
    .await;
}

fn initialize_job_items(
    state: &AppState,
    job: &mut JobRecord,
    expanded: Vec<(Platform, String, String, String, Option<f64>)>,
) {
    let mut used_filenames = HashSet::new();
    job.items = expanded
        .into_iter()
        .enumerate()
        .map(|(idx, (platform, url, id, title, duration))| {
            let safe_name = if job.audio_only {
                None
            } else {
                Some(unique_mp4_filename(&title, &id, &mut used_filenames))
            };
            JobItemRecord {
                id: format!("{}-{}", job.id, idx + 1),
                job_id: job.id.clone(),
                position: idx + 1,
                platform,
                source_url: url,
                title,
                duration_seconds: duration,
                status: ItemStatus::Pending,
                download_progress: None,
                compress_progress: None,
                encoder_used: None,
                audio_strategy: None,
                audio_bitrate_kbps: None,
                output_filename: safe_name,
                output_size_bytes: None,
                warning: None,
                error: None,
            }
        })
        .collect();
    job.total_items = job.items.len();
    job.stage = JobStage::Queued;
    job.overall_progress = Some(0.0);
    job.updated_at = Utc::now();
    state.publish_job(job);
}

#[allow(clippy::too_many_arguments)]
fn spawn_item_tasks(
    state: &AppState,
    shared: &Arc<SharedJob>,
    job: &JobRecord,
    out_dir: &Path,
    work_dir: &Path,
    nvenc_available: bool,
    item_timeout: Duration,
    cancel: &CancellationToken,
) -> (JoinSet<ItemOutcome>, HashMap<tokio::task::Id, usize>) {
    let mut join_set = JoinSet::new();
    let mut task_map = HashMap::with_capacity(job.items.len());
    let quality = job.quality;
    let max_size_mb = job.max_size_mb;
    let audio_only = job.audio_only;
    let audio_format = job.audio_format;

    for (idx, item) in job.items.iter().enumerate() {
        let state_item = state.clone();
        let shared_item = shared.clone();
        let cancel_item = cancel.clone();
        let out_dir_item = out_dir.to_path_buf();
        let work_dir_item = work_dir.to_path_buf();
        let src_url = item.source_url.clone();
        let item_title = item.title.clone();
        let position = item.position;
        let out_filename = item.output_filename.clone();

        let abort_handle = join_set.spawn(async move {
            process_single_item(
                state_item,
                shared_item,
                idx,
                position,
                src_url,
                item_title,
                out_filename,
                out_dir_item,
                work_dir_item,
                quality,
                max_size_mb,
                audio_only,
                audio_format,
                nvenc_available,
                item_timeout,
                cancel_item,
            )
            .await
        });
        task_map.insert(abort_handle.id(), idx);
    }

    (join_set, task_map)
}

struct OutcomeSummary {
    successful_files: Vec<(usize, String, PathBuf)>,
    used_nvenc: bool,
    used_cpu_fallback: bool,
    used_cpu: bool,
    used_direct: bool,
    used_stream_copy: bool,
    was_cancelled: bool,
}

async fn collect_item_outcomes(
    state: &AppState,
    shared: &Arc<SharedJob>,
    mut join_set: JoinSet<ItemOutcome>,
    task_map: HashMap<tokio::task::Id, usize>,
) -> OutcomeSummary {
    let mut summary = OutcomeSummary {
        successful_files: Vec::new(),
        used_nvenc: false,
        used_cpu_fallback: false,
        used_cpu: false,
        used_direct: false,
        used_stream_copy: false,
        was_cancelled: false,
    };

    while let Some(res) = join_set.join_next_with_id().await {
        match res {
            Ok((_id, ItemOutcome::Ready { position, filename, path, encoder })) => {
                match encoder {
                    EncoderKind::Direct => summary.used_direct = true,
                    EncoderKind::Nvenc => summary.used_nvenc = true,
                    EncoderKind::CpuFallback => summary.used_cpu_fallback = true,
                    EncoderKind::Cpu => summary.used_cpu = true,
                    EncoderKind::StreamCopy => summary.used_stream_copy = true,
                }
                summary.successful_files.push((position, filename, path));
            }
            Ok((_id, ItemOutcome::Failed { encoder })) => {
                if encoder == Some(EncoderKind::CpuFallback) {
                    summary.used_cpu_fallback = true;
                }
            }
            Ok((_id, ItemOutcome::Cancelled)) => {
                summary.was_cancelled = true;
            }
            Err(join_err) => {
                let task_id = join_err.id();
                tracing::error!(error = %join_err, "item worker task panicked or aborted");
                if let Some(&idx) = task_map.get(&task_id) {
                    fail_shared_item(
                        state,
                        shared,
                        idx,
                        "Internal error while processing this video.".to_owned(),
                    );
                }
            }
        }
    }

    summary
}

#[allow(clippy::too_many_arguments)]
async fn finalize_job_output(
    state: &AppState,
    job: &mut JobRecord,
    mut summary: OutcomeSummary,
    force_zip: bool,
    job_dir: &Path,
    out_dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    timed_out: &Arc<AtomicBool>,
) {
    summary.successful_files.sort_by_key(|(pos, _, _)| *pos);
    let ordered_files: Vec<(String, PathBuf)> = summary
        .successful_files
        .into_iter()
        .map(|(_, name, path)| (name, path))
        .collect();

    if ordered_files.is_empty() {
        job.encoder_mode = summary
            .used_cpu_fallback
            .then(|| "cpu_fallback".to_owned());
        cleanup_job_dir(job_dir).await;
        mark_failed(
            state,
            job,
            if job.audio_only {
                "All audio items in this job failed to process. Check the per-item errors below."
            } else {
                "All videos in this job failed to process. Check the per-item errors below."
            },
        );
        return;
    }

    job.encoder_mode = Some(if summary.used_cpu_fallback {
        "cpu_fallback".to_owned()
    } else if summary.used_nvenc && summary.used_cpu {
        "nvenc+cpu".to_owned()
    } else if (summary.used_direct || summary.used_stream_copy)
        && (summary.used_nvenc || summary.used_cpu)
    {
        "mixed".to_owned()
    } else if summary.used_stream_copy && summary.used_cpu && job.audio_only {
        "stream_copy+cpu".to_owned()
    } else if summary.used_nvenc {
        "nvenc".to_owned()
    } else if summary.used_cpu {
        "cpu".to_owned()
    } else if summary.used_direct && summary.used_stream_copy {
        "direct+remux".to_owned()
    } else if summary.used_direct {
        "direct".to_owned()
    } else {
        "stream_copy".to_owned()
    });

    if ordered_files.len() == 1 && !force_zip {
        let (filename, path) = &ordered_files[0];
        let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        job.output_filename = Some(filename.clone());
        job.output_kind = Some(if job.audio_only {
            "audio".to_owned()
        } else {
            "mp4".to_owned()
        });
        job.output_size_bytes = Some(size);
    } else if !package_zip_output(state, job, ordered_files, job_dir, out_dir, cancel_flag, timed_out).await {
        return;
    }

    job.stage = if job.failed_items > 0 {
        JobStage::PartialFailure
    } else {
        JobStage::Ready
    };
    job.active_items = 0;
    job.current_title = None;
    job.overall_progress = Some(100.0);
    job.updated_at = Utc::now();
    job.expires_at = Utc::now() + ChronoDuration::minutes(state.config.retention_minutes);
    state.publish_job(job);
}

async fn package_zip_output(
    state: &AppState,
    job: &mut JobRecord,
    ordered_files: Vec<(String, PathBuf)>,
    job_dir: &Path,
    out_dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    timed_out: &Arc<AtomicBool>,
) -> bool {
    job.stage = JobStage::PackagingZip;
    job.active_items = 0;
    job.current_title = Some(format!(
        "Packaging {} {} files into ZIP",
        ordered_files.len(),
        if job.audio_only { "audio" } else { "MP4" }
    ));
    job.updated_at = Utc::now();
    state.publish_job(job);

    let short_id: String = job.id.chars().take(8).collect();
    let zip_name = format!("tydl-{short_id}.zip");
    let zip_path = out_dir.join(&zip_name);
    let flag = cancel_flag.clone();
    let mp4_paths: Vec<PathBuf> = ordered_files.iter().map(|(_, p)| p.clone()).collect();

    let zip_res = tokio::task::spawn_blocking(move || {
        create_mp4_zip(&ordered_files, &zip_path, &flag)
    })
    .await
    .map_err(|_| "ZIP packager task failed.".to_owned())
    .and_then(|r| r);

    match zip_res {
        Ok(zip_size) => {
            for mp4_path in &mp4_paths {
                let _ = tokio::fs::remove_file(mp4_path).await;
            }
            job.output_filename = Some(zip_name);
            job.output_kind = Some("zip".to_owned());
            job.output_size_bytes = Some(zip_size);
            true
        }
        Err(e) if e == "Cancelled" => {
            cleanup_job_dir(job_dir).await;
            mark_stopped(state, job, timed_out.load(Ordering::Relaxed));
            false
        }
        Err(err) => {
            cleanup_job_dir(job_dir).await;
            mark_failed(state, job, &err);
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_single_item(
    state: AppState,
    shared: Arc<SharedJob>,
    idx: usize,
    position: usize,
    src_url: String,
    item_title: String,
    video_out_filename: Option<String>,
    out_dir: PathBuf,
    work_dir: PathBuf,
    quality: QualityPreset,
    max_size_mb: Option<f64>,
    audio_only: bool,
    audio_format: AudioFormat,
    nvenc_available: bool,
    item_timeout: Duration,
    cancel: CancellationToken,
) -> ItemOutcome {
    if cancel.is_cancelled() {
        cancel_shared_item(&state, &shared, idx);
        return ItemOutcome::Cancelled;
    }

    if let Some(ref name) = video_out_filename {
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            fail_shared_item(&state, &shared, idx, "Invalid output filename generated.".to_owned());
            return ItemOutcome::Failed { encoder: None };
        }
    }

    // Acquire global download slot (shared across ALL users and jobs) before creating work dir.
    let dl_permit = match state.scheduler.acquire_download(&cancel).await {
        Ok(p) => p,
        Err(e) if e == "Cancelled" => {
            cancel_shared_item(&state, &shared, idx);
            return ItemOutcome::Cancelled;
        }
        Err(err) => {
            fail_shared_item(&state, &shared, idx, err);
            return ItemOutcome::Failed { encoder: None };
        }
    };

    // Re-check disk quota right before downloading to guard against parallel playlist disk spikes.
    let jobs_dir = state.config.jobs_dir();
    let disk_used = tokio::task::spawn_blocking(move || directory_size_bytes(&jobs_dir))
        .await
        .unwrap_or(0);
    if disk_used >= state.config.max_disk_usage_bytes {
        drop(dl_permit);
        fail_shared_item(
            &state,
            &shared,
            idx,
            "Server temporary storage is full; skipped this item to protect disk capacity."
                .to_owned(),
        );
        return ItemOutcome::Failed { encoder: None };
    }

    let item_work = work_dir.join(format!("item_{position}"));
    if let Err(e) = tokio::fs::create_dir_all(&item_work).await {
        drop(dl_permit);
        tracing::error!(error = %e, "failed creating item work dir");
        fail_shared_item(
            &state,
            &shared,
            idx,
            "Unable to initialize working directory for this item.".to_owned(),
        );
        return ItemOutcome::Failed { encoder: None };
    }

    shared.update_and_publish(&state, true, |job| {
        job.items[idx].status = ItemStatus::Downloading;
        job.items[idx].download_progress = Some(0.0);
    });

    let (source_path, muxed_by_ytdlp) = if audio_only {
        match download_audio(
            &state.config.ytdlp_bin,
            &state.config.ffmpeg_bin,
            &state.config.cache_dir(),
            &src_url,
            &item_work,
            audio_format,
            state.config.max_source_filesize_bytes,
            item_timeout,
            &cancel,
            |pct| {
                shared.update_and_publish(&state, pct >= 99.9, |job| {
                    job.items[idx].download_progress = Some(pct);
                });
            },
        )
        .await
        {
            Ok(p) => (p, false),
            Err(e) if e == "Cancelled" => {
                drop(dl_permit);
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cancel_shared_item(&state, &shared, idx);
                return ItemOutcome::Cancelled;
            }
            Err(err) => {
                drop(dl_permit);
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_shared_item(&state, &shared, idx, err);
                return ItemOutcome::Failed { encoder: None };
            }
        }
    } else {
        match download_video(
            &state.config.ytdlp_bin,
            &state.config.ffmpeg_bin,
            &state.config.cache_dir(),
            &src_url,
            &item_work,
            quality.height_cap(),
            state.config.max_source_filesize_bytes,
            item_timeout,
            &cancel,
            |pct| {
                shared.update_and_publish(&state, pct >= 99.9, |job| {
                    job.items[idx].download_progress = Some(pct);
                });
            },
        )
        .await
        {
            Ok(media) => (media.path, media.muxed_by_ytdlp),
            Err(e) if e == "Cancelled" => {
                drop(dl_permit);
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cancel_shared_item(&state, &shared, idx);
                return ItemOutcome::Cancelled;
            }
            Err(err) => {
                drop(dl_permit);
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_shared_item(&state, &shared, idx, err);
                return ItemOutcome::Failed { encoder: None };
            }
        }
    };

    // Immediately release the download slot BEFORE probing/remuxing/encoding!
    drop(dl_permit);

    shared.update_and_publish(&state, true, |job| {
        job.items[idx].download_progress = Some(100.0);
        job.items[idx].status = if audio_only {
            ItemStatus::Compressing
        } else {
            ItemStatus::Verifying
        };
        if audio_only {
            job.items[idx].compress_progress = Some(0.0);
        }
    });

    let info = {
        let _io_permit = match state.scheduler.acquire_media_io(&cancel).await {
            Ok(p) => p,
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cancel_shared_item(&state, &shared, idx);
                return ItemOutcome::Cancelled;
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_shared_item(&state, &shared, idx, err);
                return ItemOutcome::Failed { encoder: None };
            }
        };
        match probe_media(&state.config.ffprobe_bin, &source_path, &cancel).await {
            Ok(i) => i,
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cancel_shared_item(&state, &shared, idx);
                return ItemOutcome::Cancelled;
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_shared_item(&state, &shared, idx, err);
                return ItemOutcome::Failed { encoder: None };
            }
        }
    };

    shared.update_and_publish(&state, false, |job| {
        job.items[idx].duration_seconds = Some(info.duration_seconds);
    });

    if audio_only {
        let jobs_dir_audio = state.config.jobs_dir();
        let disk_used_audio =
            tokio::task::spawn_blocking(move || directory_size_bytes(&jobs_dir_audio))
                .await
                .unwrap_or(0);
        let remaining_quota = state
            .config
            .max_disk_usage_bytes
            .saturating_sub(disk_used_audio)
            .min(state.config.max_source_filesize_bytes);
        if remaining_quota < 1_000_000 {
            let _ = tokio::fs::remove_dir_all(&item_work).await;
            fail_shared_item(
                &state,
                &shared,
                idx,
                "Server temporary storage is full; skipped audio conversion.".to_owned(),
            );
            return ItemOutcome::Failed { encoder: None };
        }
        let audio_res = extract_audio_only(
            &state.config.ffmpeg_bin,
            &source_path,
            &item_work,
            &info,
            audio_format,
            quality,
            Some(remaining_quota),
            item_timeout,
            &state.scheduler,
            &cancel,
            |pct| {
                shared.update_and_publish(&state, pct >= 99.9, |job| {
                    job.items[idx].compress_progress = Some(pct);
                });
            },
        )
        .await;

        let extracted = match audio_res {
            Ok(a) => a,
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cancel_shared_item(&state, &shared, idx);
                return ItemOutcome::Cancelled;
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_shared_item(&state, &shared, idx, err);
                return ItemOutcome::Failed { encoder: None };
            }
        };

        let out_filename = shared.allocate_unique_filename(
            &item_title,
            &format!("audio-{position}"),
            extracted.extension,
        );
        if out_filename.contains('/') || out_filename.contains('\\') || out_filename.contains("..") {
            let _ = tokio::fs::remove_dir_all(&item_work).await;
            fail_shared_item(&state, &shared, idx, "Invalid output filename generated.".to_owned());
            return ItemOutcome::Failed { encoder: None };
        }
        let final_audio = out_dir.join(&out_filename);
        if let Err(e) = tokio::fs::rename(&extracted.temp_path, &final_audio).await {
            tracing::error!(error = %e, "failed moving extracted audio into output dir");
            let _ = tokio::fs::remove_dir_all(&item_work).await;
            fail_shared_item(
                &state,
                &shared,
                idx,
                "Unable to finalize extracted audio file.".to_owned(),
            );
            return ItemOutcome::Failed { encoder: None };
        }
        let _ = tokio::fs::remove_dir_all(&item_work).await;

        let encoder_used = extracted.encoder_used;
        shared.update_and_publish(&state, true, |job| {
            job.items[idx].status = ItemStatus::Ready;
            job.items[idx].compress_progress = Some(100.0);
            job.items[idx].encoder_used = Some(encoder_used);
            job.items[idx].audio_strategy = Some(extracted.audio_strategy);
            job.items[idx].audio_bitrate_kbps = extracted.audio_bitrate_kbps;
            job.items[idx].output_filename = Some(out_filename.clone());
            job.items[idx].output_size_bytes = Some(extracted.output_size_bytes);
            job.items[idx].warning = extracted.warning;
            job.completed_items += 1;
        });
        return ItemOutcome::Ready {
            position,
            filename: out_filename,
            path: final_audio,
            encoder: encoder_used,
        };
    }

    let out_filename = video_out_filename.unwrap_or_else(|| format!("video-{position}.mp4"));
    let final_mp4 = out_dir.join(&out_filename);

    // Path A: Direct delivery of already-compatible MP4 without invoking FFmpeg in tydl-server.
    if can_direct_deliver_mp4(&source_path, &info, quality, max_size_mb) {
        if let Err(e) = tokio::fs::rename(&source_path, &final_mp4).await {
            tracing::error!(error = %e, "failed moving direct MP4 into output dir");
            let _ = tokio::fs::remove_dir_all(&item_work).await;
            fail_shared_item(
                &state,
                &shared,
                idx,
                "Unable to finalize downloaded MP4 file.".to_owned(),
            );
            return ItemOutcome::Failed { encoder: None };
        }
        let _ = tokio::fs::remove_dir_all(&item_work).await;
        let actual_size = tokio::fs::metadata(&final_mp4)
            .await
            .map(|m| m.len())
            .unwrap_or(info.file_size_bytes);
        let encoder_used = if muxed_by_ytdlp {
            EncoderKind::StreamCopy
        } else {
            EncoderKind::Direct
        };
        tracing::info!(
            position,
            path = if muxed_by_ytdlp { "ytdlp_mux_mp4" } else { "direct_zero_ffmpeg" },
            size_bytes = actual_size,
            "delivered original-quality MP4 without transcoding"
        );
        shared.update_and_publish(&state, true, |job| {
            job.items[idx].status = ItemStatus::Ready;
            job.items[idx].compress_progress = None;
            job.items[idx].encoder_used = Some(encoder_used);
            job.items[idx].audio_strategy = Some(AudioStrategy::Copy);
            job.items[idx].audio_bitrate_kbps = info
                .audio_bitrate_bps
                .and_then(|b| u32::try_from(b / 1000).ok());
            job.items[idx].output_size_bytes = Some(actual_size);
            job.completed_items += 1;
        });
        return ItemOutcome::Ready {
            position,
            filename: out_filename,
            path: final_mp4,
            encoder: encoder_used,
        };
    }

    let req = TranscodeRequest {
        ffmpeg_bin: &state.config.ffmpeg_bin,
        input: &source_path,
        output: &final_mp4,
        work_dir: &item_work,
        info: &info,
        quality,
        max_size_mb,
        nvenc_available,
        timeout: item_timeout,
    };

    let enc_res = transcode_to_mp4(
        &req,
        &state.scheduler,
        &cancel,
        |kind| {
            shared.update_and_publish(&state, true, |job| {
                job.items[idx].status = if kind == EncoderKind::StreamCopy {
                    ItemStatus::Remuxing
                } else {
                    ItemStatus::Compressing
                };
                job.items[idx].compress_progress = Some(0.0);
            });
        },
        |pct| {
            shared.update_and_publish(&state, pct >= 99.9, |job| {
                job.items[idx].compress_progress = Some(pct);
            });
        },
    )
    .await;

    let _ = tokio::fs::remove_dir_all(&item_work).await;

    match enc_res {
        Ok(encoded) => {
            let encoder_used = encoded.encoder_used;
            shared.update_and_publish(&state, true, |job| {
                job.items[idx].status = ItemStatus::Ready;
                job.items[idx].compress_progress = Some(100.0);
                job.items[idx].encoder_used = Some(encoded.encoder_used);
                job.items[idx].audio_strategy = Some(encoded.audio_strategy);
                job.items[idx].audio_bitrate_kbps = encoded.audio_bitrate_kbps;
                job.items[idx].output_size_bytes = Some(encoded.output_size_bytes);
                job.items[idx].warning = encoded.warning;
                job.completed_items += 1;
            });
            ItemOutcome::Ready {
                position,
                filename: out_filename,
                path: final_mp4,
                encoder: encoder_used,
            }
        }
        Err(e) if e == "Cancelled" => {
            let _ = tokio::fs::remove_file(&final_mp4).await;
            cancel_shared_item(&state, &shared, idx);
            ItemOutcome::Cancelled
        }
        Err(err) => {
            let _ = tokio::fs::remove_file(&final_mp4).await;
            fail_shared_item(&state, &shared, idx, err);
            ItemOutcome::Failed { encoder: None }
        }
    }
}

async fn resolve_all_links(
    state: &AppState,
    job: &mut JobRecord,
    links: &[ValidatedLink],
    cancel: &CancellationToken,
) -> Option<Vec<(Platform, String, String, String, Option<f64>)>> {
    let has_playlist = links.iter().any(|l| l.kind == LinkKind::Playlist);
    job.stage = if has_playlist {
        JobStage::ExtractingPlaylists
    } else {
        JobStage::ResolvingUrls
    };
    job.updated_at = Utc::now();
    state.publish_job(job);

    let max_total = state.config.max_total_items_per_job;
    let resolve_deadline = tokio::time::Instant::now() + MAX_TOTAL_RESOLVE_DURATION;
    let mut expanded = Vec::new();
    let mut seen_urls = HashSet::new();

    for link in links {
        if cancel.is_cancelled() {
            return None;
        }
        let remaining_time = resolve_deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining_time.is_zero() {
            job.warnings.push(
                "Link resolution exceeded time limit; queued the videos resolved so far.".to_owned(),
            );
            break;
        }
        if expanded.len() >= max_total {
            job.warnings.push(format!(
                "Reached the per-job limit of {max_total} videos. Remaining links were not queued."
            ));
            break;
        }

        if let Some(handled) =
            try_resolve_via_invidious(state, job, link, max_total, &mut expanded, &mut seen_urls, cancel)
                .await
        {
            if handled {
                continue;
            }
            return None;
        }

        let remaining = max_total.saturating_sub(expanded.len());
        let cap = state.config.max_playlist_items.min(remaining);
        let per_link_timeout = remaining_time.min(Duration::from_secs(90));
        let dl_permit = match state.scheduler.acquire_download(cancel).await {
            Ok(p) => p,
            Err(_) => return None,
        };
        let resolved = resolve_url(
            &state.config.ytdlp_bin,
            &state.config.cache_dir(),
            &link.canonical_url,
            link.kind == LinkKind::Playlist,
            cap,
            per_link_timeout,
            cancel,
        )
        .await;
        drop(dl_permit);

        match resolved {
            Ok((entries, warns)) => {
                job.warnings.extend(warns);
                for entry in entries {
                    if seen_urls.insert(entry.url.clone()) {
                        expanded.push((
                            link.platform,
                            entry.url,
                            entry.id,
                            entry.title,
                            entry.duration_seconds,
                        ));
                    }
                }
            }
            Err(e) if e == "Cancelled" => return None,
            Err(err) => job.warnings.push(format!("Could not resolve link: {err}")),
        }
    }

    (!expanded.is_empty()).then_some(expanded)
}

/// Returns `Some(true)` if resolved via Invidious, `Some(false)` if cancelled, `None` to fall back to yt-dlp.
#[allow(clippy::too_many_arguments)]
async fn try_resolve_via_invidious(
    state: &AppState,
    job: &mut JobRecord,
    link: &ValidatedLink,
    max_total: usize,
    expanded: &mut Vec<(Platform, String, String, String, Option<f64>)>,
    seen_urls: &mut HashSet<String>,
    cancel: &CancellationToken,
) -> Option<bool> {
    if link.platform != Platform::YouTube {
        return None;
    }
    let id_hint = link.id_hint.as_deref()?;

    if link.kind == LinkKind::Playlist {
        let pl = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Some(false),
            res = state.invidious.fetch_playlist(id_hint) => res?,
        };
        let remaining = max_total.saturating_sub(expanded.len());
        let cap = state.config.max_playlist_items.min(remaining);
        let mut added = 0usize;
        let mut total_unique = 0usize;
        for v in pl.videos {
            let canonical = format!("https://www.youtube.com/watch?v={}", v.video_id);
            if seen_urls.contains(&canonical) {
                continue;
            }
            total_unique += 1;
            if added < cap {
                seen_urls.insert(canonical.clone());
                expanded.push((
                    Platform::YouTube,
                    canonical,
                    v.video_id,
                    v.title,
                    v.length_seconds,
                ));
                added += 1;
            }
        }
        if total_unique > cap {
            job.warnings.push(format!(
                "Playlist has {total_unique} unique videos, exceeding available limit {cap}. Queued first {cap} items."
            ));
        }
        return Some(added > 0);
    }

    let meta = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Some(false),
        res = state.invidious.fetch_video_meta(id_hint) => res?,
    };
    if seen_urls.insert(link.canonical_url.clone()) {
        expanded.push((
            Platform::YouTube,
            link.canonical_url.clone(),
            id_hint.to_owned(),
            meta.title,
            meta.length_seconds,
        ));
    }
    Some(true)
}

fn fail_shared_item(state: &AppState, shared: &SharedJob, idx: usize, err: String) {
    shared.update_and_publish(state, true, |job| {
        job.items[idx].status = ItemStatus::Failed;
        job.items[idx].error = Some(err);
        job.failed_items += 1;
    });
}

fn cancel_shared_item(state: &AppState, shared: &SharedJob, idx: usize) {
    shared.update_and_publish(state, true, |job| {
        job.items[idx].status = ItemStatus::Cancelled;
    });
}

fn cancel_incomplete_items(job: &mut JobRecord) {
    for item in &mut job.items {
        if matches!(
            item.status,
            ItemStatus::Pending
                | ItemStatus::Downloading
                | ItemStatus::Remuxing
                | ItemStatus::Compressing
                | ItemStatus::Verifying
        ) {
            item.status = ItemStatus::Cancelled;
        }
    }
}

fn recompute_job_summary(job: &mut JobRecord) {
    if job.items.is_empty() {
        job.overall_progress = None;
        job.active_items = 0;
        return;
    }

    let mut active_dl = 0usize;
    let mut active_verify = 0usize;
    let mut active_remux = 0usize;
    let mut active_enc = 0usize;
    let mut first_active_title: Option<String> = None;
    let mut sum = 0.0f32;

    for item in &job.items {
        let frac = match item.status {
            ItemStatus::Ready | ItemStatus::Failed | ItemStatus::Cancelled => 1.0,
            ItemStatus::Downloading => {
                active_dl += 1;
                if first_active_title.is_none() {
                    first_active_title = Some(item.title.clone());
                }
                item.download_progress.unwrap_or(0.0) / 100.0 * 0.55
            }
            ItemStatus::Verifying => {
                active_verify += 1;
                if first_active_title.is_none() {
                    first_active_title = Some(item.title.clone());
                }
                0.56
            }
            ItemStatus::Remuxing => {
                active_remux += 1;
                if first_active_title.is_none() {
                    first_active_title = Some(item.title.clone());
                }
                0.60 + (item.compress_progress.unwrap_or(0.0) / 100.0 * 0.35)
            }
            ItemStatus::Compressing => {
                active_enc += 1;
                if first_active_title.is_none() {
                    first_active_title = Some(item.title.clone());
                }
                0.58 + (item.compress_progress.unwrap_or(0.0) / 100.0 * 0.40)
            }
            ItemStatus::Pending => 0.0,
        };
        sum += frac;
    }

    let total_active = active_dl + active_verify + active_remux + active_enc;
    job.active_items = total_active;
    job.overall_progress = Some(((sum / (job.items.len() as f32)) * 100.0).clamp(0.0, 100.0));

    if active_dl > 0 {
        job.stage = JobStage::Downloading;
    } else if active_enc > 0 {
        job.stage = JobStage::Compressing;
    } else if active_remux > 0 {
        job.stage = JobStage::Remuxing;
    }

    job.current_title = if total_active > 1 {
        Some(format!(
            "Processing {total_active} {} concurrently",
            if job.audio_only { "audio tracks" } else { "videos" }
        ))
    } else {
        first_active_title
    };
}

fn mark_stopped(state: &AppState, job: &mut JobRecord, was_timeout: bool) {
    if was_timeout {
        mark_failed(state, job, "Job exceeded maximum execution time limit.");
    } else {
        mark_cancelled(state, job);
    }
}

fn mark_failed(state: &AppState, job: &mut JobRecord, message: &str) {
    job.stage = JobStage::Failed;
    job.error = Some(message.to_owned());
    job.active_items = 0;
    job.current_title = None;
    job.updated_at = Utc::now();
    job.expires_at = Utc::now() + ChronoDuration::minutes(state.config.retention_minutes);
    state.publish_job(job);
}

fn mark_cancelled(state: &AppState, job: &mut JobRecord) {
    job.stage = JobStage::Cancelled;
    job.error = Some("Job cancelled by user.".to_owned());
    job.active_items = 0;
    job.current_title = None;
    job.updated_at = Utc::now();
    job.expires_at = Utc::now() + ChronoDuration::minutes(5);
    state.publish_job(job);
}

async fn cleanup_job_dir(path: &Path) {
    if tokio::fs::symlink_metadata(path).await.is_ok() {
        if let Err(e) = tokio::fs::remove_dir_all(path).await {
            tracing::warn!(error = %e, "failed cleaning up job directory");
        }
    }
}
