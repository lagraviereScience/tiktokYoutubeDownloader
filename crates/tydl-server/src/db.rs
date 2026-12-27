//! SQLite persistence layer using parameterized queries and WAL mode.

use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tydl_core::{
    AudioFormat, AudioStrategy, EncoderKind, ItemStatus, JobStage, Platform, QualityPreset,
};

/// Persistent job record returned to API callers (token is omitted in public snapshots).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    #[serde(skip_serializing)]
    pub token: String,
    pub stage: JobStage,
    pub quality: QualityPreset,
    pub max_size_mb: Option<f64>,
    #[serde(default)]
    pub audio_only: bool,
    #[serde(default)]
    pub audio_format: AudioFormat,
    pub total_items: usize,
    pub completed_items: usize,
    pub failed_items: usize,
    pub active_items: usize,
    pub current_title: Option<String>,
    pub overall_progress: Option<f32>,
    pub encoder_mode: Option<String>,
    pub output_filename: Option<String>,
    pub output_kind: Option<String>,
    pub output_size_bytes: Option<u64>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub items: Vec<JobItemRecord>,
}

/// Persistent per-video item state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobItemRecord {
    pub id: String,
    pub job_id: String,
    pub position: usize,
    pub platform: Platform,
    #[serde(skip_serializing)]
    pub source_url: String,
    pub title: String,
    pub duration_seconds: Option<f64>,
    pub status: ItemStatus,
    pub download_progress: Option<f32>,
    pub compress_progress: Option<f32>,
    pub encoder_used: Option<EncoderKind>,
    pub audio_strategy: Option<AudioStrategy>,
    pub audio_bitrate_kbps: Option<u32>,
    pub output_filename: Option<String>,
    pub output_size_bytes: Option<u64>,
    pub warning: Option<String>,
    pub error: Option<String>,
}

/// Thread-safe handle to the SQLite database.
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Open or create the SQLite database at `path` and run schema migrations.
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("Failed to open SQLite: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;

             CREATE TABLE IF NOT EXISTS jobs (
                 id TEXT PRIMARY KEY,
                 token TEXT NOT NULL,
                 stage TEXT NOT NULL,
                 quality TEXT NOT NULL,
                 max_size_mb REAL,
                 audio_only INTEGER NOT NULL DEFAULT 0,
                 audio_format TEXT NOT NULL DEFAULT 'm4a',
                 total_items INTEGER NOT NULL DEFAULT 0,
                 completed_items INTEGER NOT NULL DEFAULT 0,
                 failed_items INTEGER NOT NULL DEFAULT 0,
                 active_items INTEGER NOT NULL DEFAULT 0,
                 current_title TEXT,
                 overall_progress REAL,
                 encoder_mode TEXT,
                 output_filename TEXT,
                 output_kind TEXT,
                 output_size_bytes INTEGER,
                 warnings_json TEXT NOT NULL DEFAULT '[]',
                 error TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL,
                 expires_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS job_items (
                 id TEXT PRIMARY KEY,
                 job_id TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 platform TEXT NOT NULL,
                 source_url TEXT NOT NULL,
                 title TEXT NOT NULL,
                 duration_seconds REAL,
                 status TEXT NOT NULL,
                 download_progress REAL,
                 compress_progress REAL,
                 encoder_used TEXT,
                 audio_strategy TEXT,
                 audio_bitrate_kbps INTEGER,
                 output_filename TEXT,
                 output_size_bytes INTEGER,
                 warning TEXT,
                 error TEXT,
                 FOREIGN KEY(job_id) REFERENCES jobs(id) ON DELETE CASCADE
             );

             CREATE INDEX IF NOT EXISTS idx_jobs_expires_at ON jobs(expires_at);
             CREATE INDEX IF NOT EXISTS idx_items_job_id ON job_items(job_id, position);",
        )
        .map_err(|e| format!("Failed to initialize schema: {e}"))?;

        // Idempotent migration for existing databases created before audio_only support.
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("Failed to begin schema migration transaction: {e}"))?;
        let migrate_res: Result<(), String> = (|| {
            let has_audio_only = {
                let mut stmt = conn
                    .prepare("PRAGMA table_info(jobs)")
                    .map_err(|e| format!("Failed to inspect jobs schema: {e}"))?;
                let cols = stmt
                    .query_map([], |r| r.get::<_, String>(1))
                    .map_err(|e| format!("Failed to query jobs columns: {e}"))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("Failed to collect jobs columns: {e}"))?;
                cols.iter().any(|c| c == "audio_only")
            };
            if !has_audio_only {
                conn.execute(
                    "ALTER TABLE jobs ADD COLUMN audio_only INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(|e| format!("Failed to migrate jobs.audio_only column: {e}"))?;
            }
            let has_audio_format = {
                let mut stmt = conn
                    .prepare("PRAGMA table_info(jobs)")
                    .map_err(|e| format!("Failed to inspect jobs schema: {e}"))?;
                let cols = stmt
                    .query_map([], |r| r.get::<_, String>(1))
                    .map_err(|e| format!("Failed to query jobs columns: {e}"))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("Failed to collect jobs columns: {e}"))?;
                cols.iter().any(|c| c == "audio_format")
            };
            if !has_audio_format {
                conn.execute(
                    "ALTER TABLE jobs ADD COLUMN audio_format TEXT NOT NULL DEFAULT 'm4a'",
                    [],
                )
                .map_err(|e| format!("Failed to migrate jobs.audio_format column: {e}"))?;
            }
            Ok(())
        })();
        match migrate_res {
            Ok(()) => conn
                .execute_batch("COMMIT;")
                .map_err(|e| format!("Failed to commit schema migration: {e}"))?,
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        match self.conn.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                tracing::error!("SQLite mutex poisoned; recovering inner connection");
                poisoned.into_inner()
            }
        }
    }

    /// Insert a new job record.
    pub fn insert_job(&self, job: &JobRecord) -> Result<(), String> {
        let warnings_json = serde_json::to_string(&job.warnings).unwrap_or_else(|_| "[]".to_owned());
        let conn = self.lock();
        conn.execute(
            "INSERT INTO jobs (
                id, token, stage, quality, max_size_mb, audio_only, audio_format, total_items, completed_items, failed_items,
                active_items, current_title, overall_progress, encoder_mode, output_filename,
                output_kind, output_size_bytes, warnings_json, error, created_at, updated_at, expires_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
            params![
                job.id,
                job.token,
                enum_to_str(&job.stage),
                enum_to_str(&job.quality),
                job.max_size_mb,
                i64::from(job.audio_only),
                enum_to_str(&job.audio_format),
                job.total_items as i64,
                job.completed_items as i64,
                job.failed_items as i64,
                job.active_items as i64,
                job.current_title,
                job.overall_progress,
                job.encoder_mode,
                job.output_filename,
                job.output_kind,
                job.output_size_bytes.map(|v| v as i64),
                warnings_json,
                job.error,
                job.created_at.to_rfc3339(),
                job.updated_at.to_rfc3339(),
                job.expires_at.to_rfc3339(),
            ],
        )
        .map_err(|e| format!("insert_job failed: {e}"))?;
        Ok(())
    }

    /// Update an existing job row and upsert its items cleanly.
    pub fn save_job_snapshot(&self, job: &JobRecord) -> Result<(), String> {
        let warnings_json = serde_json::to_string(&job.warnings).unwrap_or_else(|_| "[]".to_owned());
        let mut conn = self.lock();
        let tx = conn
            .transaction()
            .map_err(|e| format!("begin transaction failed: {e}"))?;

        tx.execute(
            "UPDATE jobs SET
                stage = ?2, total_items = ?3, completed_items = ?4, failed_items = ?5,
                active_items = ?6, current_title = ?7, overall_progress = ?8, encoder_mode = ?9,
                output_filename = ?10, output_kind = ?11, output_size_bytes = ?12,
                warnings_json = ?13, error = ?14, updated_at = ?15, expires_at = ?16
             WHERE id = ?1",
            params![
                job.id,
                enum_to_str(&job.stage),
                job.total_items as i64,
                job.completed_items as i64,
                job.failed_items as i64,
                job.active_items as i64,
                job.current_title,
                job.overall_progress,
                job.encoder_mode,
                job.output_filename,
                job.output_kind,
                job.output_size_bytes.map(|v| v as i64),
                warnings_json,
                job.error,
                job.updated_at.to_rfc3339(),
                job.expires_at.to_rfc3339(),
            ],
        )
        .map_err(|e| format!("update job failed: {e}"))?;

        for item in &job.items {
            tx.execute(
                "INSERT INTO job_items (
                    id, job_id, position, platform, source_url, title, duration_seconds, status,
                    download_progress, compress_progress, encoder_used, audio_strategy,
                    audio_bitrate_kbps, output_filename, output_size_bytes, warning, error
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    duration_seconds = excluded.duration_seconds,
                    status = excluded.status,
                    download_progress = excluded.download_progress,
                    compress_progress = excluded.compress_progress,
                    encoder_used = excluded.encoder_used,
                    audio_strategy = excluded.audio_strategy,
                    audio_bitrate_kbps = excluded.audio_bitrate_kbps,
                    output_filename = excluded.output_filename,
                    output_size_bytes = excluded.output_size_bytes,
                    warning = excluded.warning,
                    error = excluded.error",
                params![
                    item.id,
                    item.job_id,
                    item.position as i64,
                    enum_to_str(&item.platform),
                    item.source_url,
                    item.title,
                    item.duration_seconds,
                    enum_to_str(&item.status),
                    item.download_progress,
                    item.compress_progress,
                    item.encoder_used.as_ref().map(enum_to_str),
                    item.audio_strategy.as_ref().map(enum_to_str),
                    item.audio_bitrate_kbps.map(i64::from),
                    item.output_filename,
                    item.output_size_bytes.map(|v| v as i64),
                    item.warning,
                    item.error,
                ],
            )
            .map_err(|e| format!("upsert item failed: {e}"))?;
        }

        tx.commit().map_err(|e| format!("commit failed: {e}"))?;
        Ok(())
    }

    /// Fetch a job and its ordered items by ID.
    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        let conn = self.lock();
        let row = conn
            .query_row(
                "SELECT id, token, stage, quality, max_size_mb, audio_only, audio_format, total_items, completed_items,
                        failed_items, active_items, current_title, overall_progress, encoder_mode,
                        output_filename, output_kind, output_size_bytes, warnings_json, error,
                        created_at, updated_at, expires_at
                 FROM jobs WHERE id = ?1",
                params![job_id],
                |r| {
                    let stage_s: String = r.get(2)?;
                    let quality_s: String = r.get(3)?;
                    let audio_fmt_s: String = r.get(6)?;
                    let warnings_s: String = r.get(17)?;
                    let created_s: String = r.get(19)?;
                    let updated_s: String = r.get(20)?;
                    let expires_s: String = r.get(21)?;
                    Ok(JobRecord {
                        id: r.get(0)?,
                        token: r.get(1)?,
                        stage: str_to_enum(&stage_s, JobStage::Failed),
                        quality: str_to_enum(&quality_s, QualityPreset::Original),
                        max_size_mb: r.get(4)?,
                        audio_only: r.get::<_, i64>(5)? != 0,
                        audio_format: str_to_enum(&audio_fmt_s, AudioFormat::M4a),
                        total_items: r.get::<_, i64>(7)? as usize,
                        completed_items: r.get::<_, i64>(8)? as usize,
                        failed_items: r.get::<_, i64>(9)? as usize,
                        active_items: r.get::<_, i64>(10)? as usize,
                        current_title: r.get(11)?,
                        overall_progress: r.get(12)?,
                        encoder_mode: r.get(13)?,
                        output_filename: r.get(14)?,
                        output_kind: r.get(15)?,
                        output_size_bytes: r.get::<_, Option<i64>>(16)?.map(|v| v as u64),
                        warnings: serde_json::from_str(&warnings_s).unwrap_or_default(),
                        error: r.get(18)?,
                        created_at: parse_dt(&created_s),
                        updated_at: parse_dt(&updated_s),
                        expires_at: parse_dt(&expires_s),
                        items: Vec::new(),
                    })
                },
            )
            .optional()
            .map_err(|e| format!("get_job failed: {e}"))?;

        let Some(mut job) = row else {
            return Ok(None);
        };

        let mut stmt = conn
            .prepare(
                "SELECT id, job_id, position, platform, source_url, title, duration_seconds, status,
                        download_progress, compress_progress, encoder_used, audio_strategy,
                        audio_bitrate_kbps, output_filename, output_size_bytes, warning, error
                 FROM job_items WHERE job_id = ?1 ORDER BY position ASC",
            )
            .map_err(|e| format!("prepare items failed: {e}"))?;

        let items = stmt
            .query_map(params![job_id], |r| {
                let plat_s: String = r.get(3)?;
                let status_s: String = r.get(7)?;
                let enc_s: Option<String> = r.get(10)?;
                let audio_s: Option<String> = r.get(11)?;
                Ok(JobItemRecord {
                    id: r.get(0)?,
                    job_id: r.get(1)?,
                    position: r.get::<_, i64>(2)? as usize,
                    platform: str_to_enum(&plat_s, Platform::YouTube),
                    source_url: r.get(4)?,
                    title: r.get(5)?,
                    duration_seconds: r.get(6)?,
                    status: str_to_enum(&status_s, ItemStatus::Pending),
                    download_progress: r.get(8)?,
                    compress_progress: r.get(9)?,
                    encoder_used: enc_s.as_deref().and_then(parse_enum_opt),
                    audio_strategy: audio_s.as_deref().and_then(parse_enum_opt),
                    audio_bitrate_kbps: r.get::<_, Option<i64>>(12)?.map(|v| v as u32),
                    output_filename: r.get(13)?,
                    output_size_bytes: r.get::<_, Option<i64>>(14)?.map(|v| v as u64),
                    warning: r.get(15)?,
                    error: r.get(16)?,
                })
            })
            .map_err(|e| format!("query items failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect items failed: {e}"))?;

        job.items = items;
        Ok(Some(job))
    }

    /// Extend a job's retention deadline to `now + retention_minutes` (capped at `max_retention_minutes`).
    pub fn extend_expiry_capped(
        &self,
        job_id: &str,
        retention_minutes: i64,
        max_retention_minutes: i64,
    ) -> Result<Option<DateTime<Utc>>, String> {
        let Some(job) = self.get_job(job_id)? else {
            return Ok(None);
        };
        let now = Utc::now();
        let max_allowed = job.created_at + Duration::minutes(max_retention_minutes);
        let new_expiry = (now + Duration::minutes(retention_minutes)).min(max_allowed);
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET expires_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![job_id, new_expiry.to_rfc3339(), now.to_rfc3339()],
        )
        .map_err(|e| format!("extend_expiry failed: {e}"))?;
        Ok(Some(new_expiry))
    }

    /// Set a job's exact expiry timestamp.
    pub fn set_expiry(&self, job_id: &str, expires_at: DateTime<Utc>) -> Result<(), String> {
        let now = Utc::now();
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET expires_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![job_id, expires_at.to_rfc3339(), now.to_rfc3339()],
        )
        .map_err(|e| format!("set_expiry failed: {e}"))?;
        Ok(())
    }

    /// Atomically update only a job's stage (never overwrites unrelated columns).
    pub fn update_stage(&self, job_id: &str, stage: JobStage) -> Result<(), String> {
        let now = Utc::now();
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET stage = ?2, updated_at = ?3 WHERE id = ?1",
            params![job_id, enum_to_str(&stage), now.to_rfc3339()],
        )
        .map_err(|e| format!("update_stage failed: {e}"))?;
        Ok(())
    }

    /// Mark any in-flight jobs interrupted by a server restart as failed so they expire cleanly.
    pub fn fail_interrupted_jobs(&self, retention_minutes: i64) -> Result<usize, String> {
        let now = Utc::now();
        let expiry = now + Duration::minutes(retention_minutes);
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE jobs
                 SET stage = 'failed',
                     error = 'Server restarted while this job was running. Please resubmit.',
                     active_items = 0,
                     updated_at = ?1,
                     expires_at = ?2
                 WHERE stage IN ('queued','resolving_urls','extracting_playlists','extracting_direct_url','direct_ready','downloading','remuxing','compressing','packaging_zip')",
                params![now.to_rfc3339(), expiry.to_rfc3339()],
            )
            .map_err(|e| format!("fail_interrupted_jobs failed: {e}"))?;
        Ok(changed)
    }

    /// List job IDs whose `expires_at` is in the past.
    pub fn list_expired_job_ids(&self, now: DateTime<Utc>) -> Result<Vec<String>, String> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT id FROM jobs WHERE expires_at <= ?1")
            .map_err(|e| format!("prepare expired failed: {e}"))?;
        let ids = stmt
            .query_map(params![now.to_rfc3339()], |r| r.get::<_, String>(0))
            .map_err(|e| format!("query expired failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect expired failed: {e}"))?;
        Ok(ids)
    }

    /// List all active job IDs currently known in the database.
    pub fn list_all_job_ids(&self) -> Result<Vec<String>, String> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT id FROM jobs")
            .map_err(|e| format!("prepare all ids failed: {e}"))?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("query all ids failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("collect all ids failed: {e}"))?;
        Ok(ids)
    }

    /// Delete a job and its cascaded items.
    pub fn delete_job(&self, job_id: &str) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("DELETE FROM jobs WHERE id = ?1", params![job_id])
            .map_err(|e| format!("delete_job failed: {e}"))?;
        Ok(())
    }
}

fn enum_to_str<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "\"\"".to_owned())
        .trim_matches('"')
        .to_owned()
}

fn str_to_enum<T: for<'de> Deserialize<'de>>(s: &str, fallback: T) -> T {
    parse_enum_opt(s).unwrap_or(fallback)
}

fn parse_enum_opt<T: for<'de> Deserialize<'de>>(s: &str) -> Option<T> {
    serde_json::from_str(&format!("\"{s}\"")).ok()
}

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_db_and_persists_audio_only_flag() {
        let tmp = std::env::temp_dir().join(format!("tydl-db-test-{}.sqlite3", uuid::Uuid::new_v4()));
        {
            let conn = Connection::open(&tmp).unwrap();
            conn.execute_batch(
                "CREATE TABLE jobs (
                    id TEXT PRIMARY KEY,
                    token TEXT NOT NULL,
                    stage TEXT NOT NULL,
                    quality TEXT NOT NULL,
                    max_size_mb REAL,
                    total_items INTEGER NOT NULL DEFAULT 0,
                    completed_items INTEGER NOT NULL DEFAULT 0,
                    failed_items INTEGER NOT NULL DEFAULT 0,
                    active_items INTEGER NOT NULL DEFAULT 0,
                    current_title TEXT,
                    overall_progress REAL,
                    encoder_mode TEXT,
                    output_filename TEXT,
                    output_kind TEXT,
                    output_size_bytes INTEGER,
                    warnings_json TEXT NOT NULL DEFAULT '[]',
                    error TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    expires_at TEXT NOT NULL
                );",
            )
            .unwrap();
        }

        let db = Database::open(&tmp).expect("migration succeeds");
        let now = Utc::now();
        let job = JobRecord {
            id: uuid::Uuid::new_v4().to_string(),
            token: "tok".to_owned(),
            stage: JobStage::Queued,
            quality: QualityPreset::High,
            max_size_mb: None,
            audio_only: true,
            audio_format: AudioFormat::Flac,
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
            warnings: Vec::new(),
            error: None,
            created_at: now,
            updated_at: now,
            expires_at: now + Duration::minutes(60),
            items: Vec::new(),
        };
        db.insert_job(&job).unwrap();
        drop(db);

        // Re-opening the migrated DB must be idempotent and preserve existing rows.
        let reopened = Database::open(&tmp).expect("second open is idempotent");
        let loaded = reopened.get_job(&job.id).unwrap().unwrap();
        assert!(loaded.audio_only);
        assert_eq!(loaded.audio_format, AudioFormat::Flac);
        assert_eq!(loaded.quality, QualityPreset::High);
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(format!("{}-wal", tmp.display()));
        let _ = std::fs::remove_file(format!("{}-shm", tmp.display()));
    }
}
