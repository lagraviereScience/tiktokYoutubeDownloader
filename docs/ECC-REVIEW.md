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

## 4. Concurrency Scheduler & Basic/Advanced Update Review (2026-12-26)
Two independent ECC reviews (`rust-reviewer` and `security-reviewer`) audited `scheduler.rs`, `config.rs`, `state.rs`, `jobs.rs`, `ffmpeg.rs`, `ytdlp.rs`, `api.rs`, `compose.yaml`, and the new Basic/Advanced Svelte components.

### High Issues Resolved
1. **Out-of-order `SharedJob` snapshot publishing race (`jobs.rs`)** — Added `publish_mu` + `dirty` flag so concurrent item workers always persist and broadcast strictly latest job snapshots without holding the `record` mutex across DB I/O.
2. **Non-cooperative `job_timeout_seconds` abort (`jobs.rs`)** — Replaced `tokio::time::timeout` future drop with a cooperative timeout task cancelling the shared `CancellationToken`, letting `JoinSet` run `terminate_child` on process groups, remove `item_work`/`job_dir`, sync latest `shared` state, clear `current_title`, and publish `JobStage::Failed`.
3. **GPU timeout triggering CPU fallback & unbounded queue waits (`ffmpeg.rs`, `scheduler.rs`)** — Excluded `"timed out"` from GPU→CPU fallback, added type-enforced `transition_to_cpu_fallback(gpu_permit, cancel)` and `transition_to_cpu_retry(permit, cancel)` that take ownership and drop the GPU permit before acquiring a CPU slot, and wrapped fallback/retry queue waits in `tokio::time::timeout(remaining, ...)`.
4. **Panicked `JoinSet` item task leaving non-terminal status (`jobs.rs`)** — Switched to `join_next_with_id()` with a task-ID map so panicked/aborted tasks call `fail_shared_item` and accurately yield `PartialFailure` when other items succeed.
5. **Unauthenticated `event_channels` memory leak (`api.rs`)** — Authorized `load_authorized_job` before `subscribe_job`, then re-loaded the snapshot after subscribing to stay both leak-free and race-free.
6. **Concurrent disk spikes & ungated media-IO (`jobs.rs`, `scheduler.rs`, `ffmpeg.rs`)** — Added a runtime disk-quota re-check after `acquire_download`, delayed `item_work` creation until after acquiring a download slot, gated `resolve_url` with `acquire_download`, added a 4-slot `media_io_sem` for `probe_media`/`remux_faststart`, bounded `libx264` decoder and encoder threads (`-threads 2`), and raised `compose.yaml` headroom to `cpus: 6`, `mem_limit: 6144m`, `pids_limit: 768`.

### Medium / Low Issues Resolved
- **Pass-2 timeout drift (`ffmpeg.rs`)** — Subtracted pass-1 duration from `attempt_deadline`.
- **All-failed `encoder_mode` (`jobs.rs`)** — Reports `None` instead of `"stream_copy"` when zero items succeed.
- **Bounded & sanitized subprocess reads/logs (`ffmpeg.rs`, `ytdlp.rs`, `config.rs`)** — Capped `ffprobe` stdout (`2 MB`) and stderr drains (`256 KB` + drain remainder to prevent child pipe deadlocks), removed raw `yt-dlp`/`ffmpeg` stderr snippets and invalid env values from logs.
- **Resilient frontend delta fixes (`App.svelte`, `LinkArea.svelte`, `ProgressView.svelte`, `api.ts`)** — Bound `ModeTabs` `disabled`, deduplicated embedded playlist chip counts, removed `undefined` health tooltips, added `rel="noopener"` and dynamic `retentionMinutes` to `ProgressView`, and stopped SSE reconnects strictly on `403`/`404`.
- **Expanded unit tests (`scheduler.rs`, `config.rs`, `api.rs`)** — Replaced `Notify`/fixed-sleep patterns with `watch` channels and `wait_until` polling, verified 10-DL/4-GPU/3-CPU/7-combined peaks, GPU→CPU release ordering, cancel/timeout waiter drops, overflow/boundary env validation, and `CreateJobRequest` playlist default (`23/23` Rust tests passing).

### Remaining Documented Trade-Offs
- No per-job active-item cap below the global `MAX_PARALLEL_DOWNLOADS=10` limit, so a single 10+ video playlist utilizes all 10 download slots when the server is idle.
- `resolve_all_links` uses a total 180s wall-time budget across links; synthetic YouTube Mix/Radio playlists (`list=RD...`) expand up to `TYDL_MAX_PLAYLIST_ITEMS=30` like regular playlists (never silently truncated).

## 5. Theme System & Customizable Appearance Review (2026-12-26)
An independent ECC `typescript-reviewer` audited `theme-init.js`, `index.html`, `themes.css`, `app.css`, `theme.ts`, `ThemeSelector.svelte`, and all migrated Svelte components (`0 CRITICAL`, `4 HIGH`, `6 MEDIUM`, `5 LOW`).

### Issues Resolved Before Deploy
1. **Prototype-chain allowlist bypass (`theme-init.js`)** — Replaced plain object bracket lookups (`VALID_MODES[x]`) with `Object.prototype.hasOwnProperty.call(...)`.
2. **Dark Violet `:hover` contrast (`themes.css`)** — Adjusted `--color-primary-hover` from `#8b5cf6` (`4.45:1`) to `#9466f7` (`4.93:1` with `#140d26`).
3. **Non-text contrast < 3:1 in Light Yellow & Light Flash Green (`themes.css`, `app.css`, `ProgressView.svelte`, `App.svelte`)** — Added `--color-primary-border` and `--color-accent-strong` tokens (`#a16207` on Yellow, `#0b6b28` on Flash Green) for button borders, progress fills, active stepper markers, status dots, and brand-mark framing.
4. **Dialog focus semantics (`ThemeSelector.svelte`)** — Switched to the WAI-ARIA Disclosure pattern (`aria-expanded`, conditional `aria-controls`, `onfocusout` close when tabbing out, capture-phase `pointerdown` outside click with `instanceof Node`, `Escape` focus return, `inset-inline-end: 0`, and `max-height` scrolling).
5. **Placeholder opacity & indeterminate stripes (`LinkArea.svelte`, `themes.css`)** — Removed `opacity: 0.82` on `textarea::placeholder` (`opacity: 1`) so placeholders pass AA on all 14 palettes; darkened stripe colors on bright themes for clear sweep visibility; added `--color-success-contrast`; synced `<meta name="theme-color">` synchronously in `theme-init.js`.
6. **Exact WCAG 2.1 verification across all 14 palettes** — `0` contrast failures across text, secondary text, subtle text on subtle surfaces, primary buttons (resting and hover), accent text, success icon contrast, and non-text `accent_strong/bg`.

### Remaining Documented Notes
- `theme.ts` maintains swatch preview hex values matching `themes.css` (`COLOR_THEMES`); keep both aligned when modifying palettes.
- No explicit `"System / Auto"` reset button in the popover (users who never toggle Light/Dark continue tracking OS preference automatically).
