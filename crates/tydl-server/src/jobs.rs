//! Asynchronous job orchestrator coordinating URL resolution, Invidious/yt-dlp,
//! FFmpeg compression, strict size verification, ZIP packaging, and cancellation.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;
use tydl_core::{
    unique_mp4_filename, EncoderKind, ItemStatus, JobStage, LinkKind, Platform, QualityPreset,
    ValidatedLink,
};
use uuid::Uuid;

use crate::db::{JobItemRecord, JobRecord};
use crate::ffmpeg::{probe_media, transcode_to_mp4, TranscodeRequest};
use crate::state::AppState;
use crate::ytdlp::{download_video, resolve_url};
use crate::zip_pkg::create_mp4_zip;

/// Create a queued job record (bounded by `queue_semaphore`) and spawn its worker task.
pub fn spawn_job(
    state: AppState,
    links: Vec<ValidatedLink>,
    quality: QualityPreset,
    max_size_mb: Option<f64>,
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
        let total_timeout = Duration::from_secs(state.config.job_timeout_seconds);
        let run_res = tokio::time::timeout(
            total_timeout,
            execute_job(&state, &mut job_state, links, force_zip, &cancel, &cancel_flag),
        )
        .await;

        if run_res.is_err() {
            cancel_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            cancel.cancel();
            let job_dir = state.config.jobs_dir().join(&job_state.id);
            cleanup_job_dir(&job_dir).await;
            job_state.stage = JobStage::Failed;
            job_state.error = Some("Job exceeded maximum execution time limit.".to_owned());
            job_state.active_items = 0;
            job_state.updated_at = Utc::now();
            job_state.expires_at =
                Utc::now() + ChronoDuration::minutes(state.config.retention_minutes);
            state.publish_job(&job_state);
        }

        state.clear_cancel_token(&job_state.id);
    });

    Ok(record)
}

async fn execute_job(
    state: &AppState,
    job: &mut JobRecord,
    links: Vec<ValidatedLink>,
    force_zip: bool,
    cancel: &CancellationToken,
    cancel_flag: &Arc<AtomicBool>,
) {
    let _job_permit = tokio::select! {
        _ = cancel.cancelled() => {
            mark_cancelled(state, job);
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

    let expanded = resolve_all_links(state, job, &links, cancel).await;
    let Some(expanded) = expanded else {
        cleanup_job_dir(&job_dir).await;
        if cancel.is_cancelled() {
            mark_cancelled(state, job);
        } else {
            mark_failed(
                state,
                job,
                "No downloadable videos could be resolved from the provided link(s).",
            );
        }
        return;
    };

    let mut used_filenames = HashSet::new();
    job.items = expanded
        .into_iter()
        .enumerate()
        .map(|(idx, (platform, url, id, title, duration))| {
            let safe_name = unique_mp4_filename(&title, &id, &mut used_filenames);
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
                output_filename: Some(safe_name),
                output_size_bytes: None,
                warning: None,
                error: None,
            }
        })
        .collect();
    job.total_items = job.items.len();
    job.overall_progress = Some(0.0);
    job.updated_at = Utc::now();
    state.publish_job(job);

    let nvenc_available = state.capabilities.read().await.nvenc_available;
    let item_timeout = Duration::from_secs(state.config.item_timeout_seconds);
    let mut successful_files: Vec<(String, PathBuf)> = Vec::new();
    let mut used_nvenc = false;
    let mut used_cpu_fallback = false;
    let mut used_cpu = false;

    for idx in 0..job.items.len() {
        if cancel.is_cancelled() {
            for rest in &mut job.items[idx..] {
                rest.status = ItemStatus::Cancelled;
            }
            cleanup_job_dir(&job_dir).await;
            mark_cancelled(state, job);
            return;
        }

        let item_work = work_dir.join(format!("item_{}", idx + 1));
        if let Err(e) = tokio::fs::create_dir_all(&item_work).await {
            tracing::error!(job_id = %job.id, error = %e, "failed creating item work dir");
            job.items[idx].status = ItemStatus::Failed;
            job.items[idx].error = Some("Unable to initialize working directory for this item.".to_owned());
            job.failed_items += 1;
            continue;
        }

        let out_filename = job.items[idx]
            .output_filename
            .clone()
            .unwrap_or_else(|| format!("video-{}.mp4", idx + 1));
        if out_filename.contains('/') || out_filename.contains('\\') || out_filename.contains("..") {
            job.items[idx].status = ItemStatus::Failed;
            job.items[idx].error = Some("Invalid output filename generated.".to_owned());
            job.failed_items += 1;
            continue;
        }
        let final_mp4 = out_dir.join(&out_filename);

        job.stage = JobStage::Downloading;
        job.active_items = 1;
        job.current_title = Some(job.items[idx].title.clone());
        job.items[idx].status = ItemStatus::Downloading;
        job.items[idx].download_progress = Some(0.0);
        job.updated_at = Utc::now();
        recompute_overall_progress(job);
        state.publish_job(job);

        let src_url = job.items[idx].source_url.clone();
        let mut last_emit = std::time::Instant::now();
        let dl_res = download_video(
            &state.config.ytdlp_bin,
            &state.config.ffmpeg_bin,
            &state.config.cache_dir(),
            &src_url,
            &item_work,
            job.quality.max_height(),
            state.config.max_source_filesize_bytes,
            item_timeout,
            cancel,
            |pct| {
                job.items[idx].download_progress = Some(pct);
                if last_emit.elapsed() >= Duration::from_millis(350) || pct >= 99.9 {
                    last_emit = std::time::Instant::now();
                    job.updated_at = Utc::now();
                    recompute_overall_progress(job);
                    state.publish_job(job);
                }
            },
        )
        .await;

        let source_path = match dl_res {
            Ok(p) => p,
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cleanup_job_dir(&job_dir).await;
                mark_cancelled(state, job);
                return;
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_item(state, job, idx, err);
                continue;
            }
        };

        job.items[idx].download_progress = Some(100.0);
        job.items[idx].status = ItemStatus::Compressing;
        job.items[idx].compress_progress = Some(0.0);
        job.stage = JobStage::Compressing;
        job.updated_at = Utc::now();
        recompute_overall_progress(job);
        state.publish_job(job);

        let info = match probe_media(&state.config.ffprobe_bin, &source_path, cancel).await {
            Ok(i) => i,
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cleanup_job_dir(&job_dir).await;
                mark_cancelled(state, job);
                return;
            }
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                fail_item(state, job, idx, err);
                continue;
            }
        };
        job.items[idx].duration_seconds = Some(info.duration_seconds);

        let ffmpeg_permit = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = tokio::fs::remove_dir_all(&item_work).await;
                cleanup_job_dir(&job_dir).await;
                mark_cancelled(state, job);
                return;
            }
            res = state.ffmpeg_semaphore.acquire() => match res {
                Ok(p) => p,
                Err(_) => {
                    let _ = tokio::fs::remove_dir_all(&item_work).await;
                    fail_item(state, job, idx, "Encoder pool unavailable.".to_owned());
                    continue;
                }
            }
        };

        let req = TranscodeRequest {
            ffmpeg_bin: &state.config.ffmpeg_bin,
            input: &source_path,
            output: &final_mp4,
            work_dir: &item_work,
            info: &info,
            quality: job.quality,
            max_size_mb: job.max_size_mb,
            nvenc_available,
            timeout: item_timeout,
        };
        let mut last_enc_emit = std::time::Instant::now();
        let enc_res = transcode_to_mp4(&req, cancel, |pct| {
            job.items[idx].compress_progress = Some(pct);
            if last_enc_emit.elapsed() >= Duration::from_millis(350) || pct >= 99.9 {
                last_enc_emit = std::time::Instant::now();
                job.updated_at = Utc::now();
                recompute_overall_progress(job);
                state.publish_job(job);
            }
        })
        .await;
        drop(ffmpeg_permit);
        let _ = tokio::fs::remove_dir_all(&item_work).await;

        match enc_res {
            Ok(encoded) => {
                match encoded.encoder_used {
                    EncoderKind::Nvenc => used_nvenc = true,
                    EncoderKind::CpuFallback => used_cpu_fallback = true,
                    EncoderKind::Cpu => used_cpu = true,
                    EncoderKind::StreamCopy => {}
                }
                job.items[idx].status = ItemStatus::Ready;
                job.items[idx].compress_progress = Some(100.0);
                job.items[idx].encoder_used = Some(encoded.encoder_used);
                job.items[idx].audio_strategy = Some(encoded.audio_strategy);
                job.items[idx].audio_bitrate_kbps = encoded.audio_bitrate_kbps;
                job.items[idx].output_size_bytes = Some(encoded.output_size_bytes);
                job.items[idx].warning = encoded.warning;
                job.completed_items += 1;
                job.active_items = 0;
                job.updated_at = Utc::now();
                recompute_overall_progress(job);
                state.publish_job(job);
                successful_files.push((out_filename, final_mp4));
            }
            Err(e) if e == "Cancelled" => {
                let _ = tokio::fs::remove_file(&final_mp4).await;
                cleanup_job_dir(&job_dir).await;
                mark_cancelled(state, job);
                return;
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&final_mp4).await;
                fail_item(state, job, idx, err);
            }
        }
    }

    let _ = tokio::fs::remove_dir_all(&work_dir).await;

    job.encoder_mode = Some(if used_cpu_fallback {
        "cpu_fallback".to_owned()
    } else if used_nvenc {
        "nvenc".to_owned()
    } else if used_cpu {
        "cpu".to_owned()
    } else {
        "stream_copy".to_owned()
    });

    if successful_files.is_empty() {
        cleanup_job_dir(&job_dir).await;
        mark_failed(
            state,
            job,
            "All videos in this job failed to process. Check the per-item errors below.",
        );
        return;
    }

    if successful_files.len() == 1 && !force_zip {
        let (filename, path) = &successful_files[0];
        let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        job.output_filename = Some(filename.clone());
        job.output_kind = Some("mp4".to_owned());
        job.output_size_bytes = Some(size);
    } else {
        job.stage = JobStage::PackagingZip;
        job.current_title = Some(format!(
            "Packaging {} MP4 files into ZIP",
            successful_files.len()
        ));
        job.updated_at = Utc::now();
        state.publish_job(job);

        let short_id: String = job.id.chars().take(8).collect();
        let zip_name = format!("tydl-{short_id}.zip");
        let zip_path = out_dir.join(&zip_name);
        let zip_path_clone = zip_path.clone();
        let flag = cancel_flag.clone();
        let mp4_paths: Vec<PathBuf> = successful_files.iter().map(|(_, p)| p.clone()).collect();

        let zip_res = tokio::task::spawn_blocking(move || {
            create_mp4_zip(&successful_files, &zip_path_clone, &flag)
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
            }
            Err(e) if e == "Cancelled" => {
                cleanup_job_dir(&job_dir).await;
                mark_cancelled(state, job);
                return;
            }
            Err(err) => {
                cleanup_job_dir(&job_dir).await;
                mark_failed(state, job, &err);
                return;
            }
        }
    }

    job.stage = if job.failed_items > 0 {
        JobStage::PartialFailure
    } else {
        JobStage::Ready
    };
    job.current_title = None;
    job.overall_progress = Some(100.0);
    job.updated_at = Utc::now();
    job.expires_at = Utc::now() + ChronoDuration::minutes(state.config.retention_minutes);
    state.publish_job(job);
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
    let resolve_timeout = Duration::from_secs(90);
    let mut expanded = Vec::new();
    let mut seen_urls = HashSet::new();

    for link in links {
        if cancel.is_cancelled() {
            return None;
        }
        if expanded.len() >= max_total {
            job.warnings.push(format!(
                "Reached the per-job limit of {max_total} videos. Remaining links were not queued."
            ));
            break;
        }

        if link.platform == Platform::YouTube {
            if let Some(id_hint) = link.id_hint.as_deref() {
                if link.kind == LinkKind::Playlist {
                    if let Some(pl) = state.invidious.fetch_playlist(id_hint).await {
                        let remaining = max_total.saturating_sub(expanded.len());
                        let take_n = state.config.max_playlist_items.min(remaining);
                        if pl.videos.len() > take_n {
                            job.warnings.push(format!(
                                "Playlist has {} videos, exceeding limit {take_n}. Queued first {take_n} items.",
                                pl.videos.len()
                            ));
                        }
                        for v in pl.videos.into_iter().take(take_n) {
                            let canonical = format!("https://www.youtube.com/watch?v={}", v.video_id);
                            if seen_urls.insert(canonical.clone()) {
                                expanded.push((
                                    Platform::YouTube,
                                    canonical,
                                    v.video_id,
                                    v.title,
                                    v.length_seconds,
                                ));
                            }
                        }
                        continue;
                    }
                } else if let Some(meta) = state.invidious.fetch_video_meta(id_hint).await {
                    if seen_urls.insert(link.canonical_url.clone()) {
                        expanded.push((
                            Platform::YouTube,
                            link.canonical_url.clone(),
                            id_hint.to_owned(),
                            meta.title,
                            meta.length_seconds,
                        ));
                    }
                    continue;
                }
            }
        }

        let remaining = max_total.saturating_sub(expanded.len());
        let cap = state.config.max_playlist_items.min(remaining);
        match resolve_url(
            &state.config.ytdlp_bin,
            &state.config.cache_dir(),
            &link.canonical_url,
            link.kind == LinkKind::Playlist,
            cap,
            resolve_timeout,
            cancel,
        )
        .await
        {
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

fn fail_item(state: &AppState, job: &mut JobRecord, idx: usize, err: String) {
    job.items[idx].status = ItemStatus::Failed;
    job.items[idx].error = Some(err);
    job.failed_items += 1;
    job.active_items = 0;
    job.updated_at = Utc::now();
    recompute_overall_progress(job);
    state.publish_job(job);
}

fn recompute_overall_progress(job: &mut JobRecord) {
    if job.items.is_empty() {
        job.overall_progress = None;
        return;
    }
    let total = job.items.len() as f32;
    let mut sum = 0.0f32;
    for item in &job.items {
        let frac = match item.status {
            ItemStatus::Ready | ItemStatus::Failed | ItemStatus::Cancelled => 1.0,
            ItemStatus::Downloading => item.download_progress.unwrap_or(0.0) / 100.0 * 0.55,
            ItemStatus::Compressing | ItemStatus::Verifying => {
                0.55 + (item.compress_progress.unwrap_or(0.0) / 100.0 * 0.45)
            }
            ItemStatus::Pending => 0.0,
        };
        sum += frac;
    }
    job.overall_progress = Some(((sum / total) * 100.0).clamp(0.0, 100.0));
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
