# ECC Code & Security Review Log

Two independent ECC reviews were performed before deployment (`rust-reviewer` and `security-reviewer`), followed by targeted remediation and re-verification via `cargo test` inside the multi-stage Docker build.

## 1. Initial Review Findings & Fixes Applied

### Critical (All Resolved)
1. **Orphan-sweep data loss on DB error (`retention.rs`)** — `list_all_job_ids().unwrap_or_default()` could treat a transient SQLite failure as "zero jobs exist" and delete live job directories. **Fixed:** aborts the orphan sweep immediately on `Err`.
2. **Rate-limit bypass via spoofed headers (`security.rs`, `api.rs`)** — `extract_client_ip()` trusted `X-Real-IP` and leftmost `X-Forwarded-For`. **Fixed:** honors `X-Forwarded-For` only from configured `TYDL_TRUSTED_PROXIES` CIDRs, walking right-to-left.
3. **Unvalidated resolved URLs & dead `is_public_ip()` (`ytdlp.rs`, `invidious.rs`, `security.rs`)** — Re-validated every resolved `yt-dlp` and Invidious URL/ID against `tydl_core::validate_single_url()` / `is_valid_yt_id()`, expanded `is_public_ip()` (IPv4-mapped IPv6, `0.0.0.0/8`, `192.0.0.0/24`, `198.18.0.0/15`, `240.0.0.0/4`, NAT64/6to4/Teredo), and enforced public DNS checks prior to `yt-dlp` execution.
4. **Collision fallback path traversal (`sanitize.rs`)** — Sanitized `fallback_id` in `unique_mp4_filename()`, stripped Unicode BiDi overrides, explicitly collapsed `".."`, and enforced a 160-byte UTF-8 stem cap to avoid `ENAMETOOLONG`.

### High (All Resolved)
5. **FFmpeg protocol SSRF & symlink lookup (`ffmpeg.rs`, `ytdlp.rs`)** — Added `-protocol_whitelist file,pipe` before `-i` on every `ffprobe`/`ffmpeg` invocation; rejected symlinks and allowlisted media extensions in `find_downloaded_source()`.
6. **Disk/queue/SSE abuse controls (`api.rs`, `jobs.rs`, `config.rs`, `security.rs`)** — Added `queue_semaphore` (`TYDL_MAX_QUEUED_JOBS`), `sse_semaphore`, `max_downloads_per_job`, `max_total_items_per_job`, `--playlist-end`, `--max-filesize`, hard cap (`10,000` keys) on `RateLimiter`, and hard absolute retention TTL (`TYDL_MAX_RETENTION_MINUTES`).
7. **Retention vs download TOCTOU race (`api.rs`, `retention.rs`, `state.rs`)** — Acquired `DownloadStreamGuard` before opening the file, re-checked `has_active_downloads()` before DB deletion, and removed blocking DB writes from `Drop`.
8. **SSE race & terminal lifecycle (`api.rs`, `api.ts`)** — Subscribed before initial DB load, reloaded DB on `RecvError::Lagged`, marked `Completed` terminal, and stopped frontend SSE retries after 403/404.
9. **Supply chain & container hardening (`Dockerfile`, `compose.yaml`)** — Pinned `yt-dlp 2026.03.17` with SHA-256 verification, removed `curl` from runtime image (replaced with `/app/tydl-server --healthcheck`), made `/app` root-owned, added `noexec,nosuid,nodev` to `/tmp` tmpfs, and narrowed `NVIDIA_DRIVER_CAPABILITIES=video`.
10. **Internal error leakage & auth headers (`ytdlp.rs`, `ffmpeg.rs`, `zip_pkg.rs`, `api.rs`, `main.rs`, `api.ts`)** — Sanitized all subprocess/IO errors returned to clients, switched frontend `fetch` calls to `Authorization: Bearer`, returned uniform `404` on missing/invalid tokens, cached `/api/health` Invidious checks (30s) and stripped exact versions/stderr/topology, and added HSTS, `Permissions-Policy`, COOP, CORP, and `object-src 'none'`.
11. **Audio-budget & FFmpeg edge cases (`budget.rs`, `ffmpeg.rs`, `zip_pkg.rs`)** — Fixed low-bitrate audio upgrade bug, `min_needed_mb` formula, odd-dimension H.264 scaling, `-map 0:V:0`, `yuv420p` stream-copy check, `work_dir` passlogs, `Cancelled`/timeout propagation from `remux_faststart`, ZIP64 + Zip Slip checks + cancel flag, and process-group termination with bounded `wait()`.

## 2. Live Integration Fixes Caught During Verification
- **NVENC probe minimum frame size (`capabilities.rs`)**: `128x72` failed on RTX 4060 Ti (`Frame Dimension less than the minimum supported value`). Fixed to `256x144`; verified `nvenc=true` inside the live container with `NVIDIA_DRIVER_CAPABILITIES=video`.
- **`yt-dlp` YouTube JS runtime (`ytdlp.rs`)**: `yt-dlp 2026.03.17` returned HTTP 403 without `--js-runtimes node`. Enabled `--js-runtimes node` on both `resolve_url` and `download_video`.
- **Serde `Platform` enum serialization (`types.rs`)**: `snake_case` emitted `"you_tube"` instead of `"youtube"`. Fixed with explicit `#[serde(rename = "youtube")]` and `#[serde(rename = "tiktok")]`.

## 3. Residual / Documented Limitations
- `yt-dlp` performs its own HTTP redirects and DNS resolution outside Rust; pre-flight DNS checks block private IPs at resolution time, while full redirect/rebinding isolation requires host/network-level egress firewalling if desired.
- `<a download>` and browser `EventSource` still require a query-string token (`?token=...`) because browsers do not attach `Authorization` headers natively to those two primitives. Mitigated with `Referrer-Policy: no-referrer`, 256-bit CSPRNG tokens, and short retention windows.
- `Cargo.lock` and `frontend/package-lock.json` are generated inside Docker rather than on the host (Rust/Cargo is not installed on the host); export them to Git in a follow-up if reproducible lockfile audits via `cargo-audit`/`npm audit` are needed.
