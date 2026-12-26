# TYDL — TikTok & YouTube Downloader

A self-hosted, account-free web application that downloads **TikTok videos**, **YouTube videos**, and **entire YouTube playlists**, converts every output to fast-start **MP4 (H.264 + AAC)** with audio quality prioritized, optionally enforces a **strict per-video maximum file size (MB)**, and automatically initiates browser downloads (direct MP4 for one video, single ZIP of separate MP4 files for multiple videos).

Live URL: **`https://tydl.kouskous.stream`**  
Portainer stack: **`media_youtube_tiktok_download`**

---

## Architecture & Tech Stack

- **Backend (`crates/tydl-server`):** Rust (`axum`, `tokio`, `rusqlite` bundled WAL, `reqwest` rustls, `zip` ZIP64, `tracing`)
- **Shared Core (`crates/tydl-core`):** Pure Rust URL parser/validator, safe filename sanitizer, and audio-first MP4 bitrate/size-budget calculator
- **WebAssembly (`crates/tydl-wasm`):** Compiles `tydl-core` via `wasm-pack` for instant client-side parsing, deduplication, and size-budget hints
- **Frontend (`frontend/`):** Svelte 5 + TypeScript + Vite with self-hosted `Archivo`, `Public Sans`, and `JetBrains Mono` fonts
- **Media Pipeline:** `yt-dlp` (pinned `2026.12.12` with SHA-256 verification, `--js-runtimes node`, and automatic HLS `m3u8` fallback on HTTP 403) + `ffmpeg` 7.x (`h264_nvenc` with automatic `libx264` CPU fallback)
- **Reverse Proxy:** Existing Traefik (`websecure` / `myresolver`) over dedicated external network `tydl_ingress`
- **Optional Invidious Integration:** Connects via internal `http://invidious:3000` (`invidious_ingress`) → fallback `https://youtube.kouskous.stream` → automatic seamless fallback to `yt-dlp`

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for full architecture diagrams and ADRs.

---

## Key Features

- **Interface (`Basic` / `Advanced` tabs):** Defaults to **Basic** (only the Link Area and **Download Now** button, using backend defaults). **Advanced** exposes video quality presets (`Small` / `Normal` / `High`), strict max size per video (MB) with live WASM budget preview, and processing details. Switching tabs shares URL state and never interrupts active downloads or results.
- **Customizable Appearance (`Light` / `Dark` + 7 Color Themes):** Compact header theme selector (accessible from both Basic and Advanced) combining **Light** or **Dark** mode with **Default**, **Pink**, **Yellow**, **Green**, **Flash Green**, **Blue**, or **Violet** (14 WCAG-verified palettes). Initial mode respects OS `prefers-color-scheme`; explicit choices persist in `localStorage` and apply pre-paint via CSP-safe `/theme-init.js` with zero theme flash.
- **Link Area & Default Whole-Playlist Downloads:** Paste one URL, comma-separated URLs, or newline-separated URLs (supports `youtube.com/watch`, `youtu.be`, `shorts`, `playlist?list=`, `youtube.kouskous.stream`, `tiktok.com/@user/video/`, `vm.tiktok.com`, `vt.tiktok.com`, `tiktok.com/t/`). YouTube playlist links — including `watch?v=...&list=...` and `youtu.be/...?list=...` — automatically expand and download the **entire playlist** as a single ZIP archive by default (bounded by `TYDL_MAX_PLAYLIST_ITEMS` / `TYDL_MAX_TOTAL_ITEMS_PER_JOB` with explicit warnings, never silently truncated).
- **Global Processing Concurrency Scheduler:** Centralized Tokio-semaphore scheduler enforcing `MAX_PARALLEL_DOWNLOADS=10`, `MAX_PARALLEL_GPU_ENCODINGS=4`, and `MAX_PARALLEL_CPU_ENCODINGS=3` globally across all users and jobs (up to 7 concurrent encodings). Prefers NVENC; spills smoothly to CPU `libx264` when GPU slots are full; drops failed GPU permits before acquiring CPU fallback slots (never bypassing CPU caps); runs stream-copy remuxes and `ffprobe` through a separate lightweight media-IO pool.
- **Quality Presets:** `Small` (480p max), `Normal` (720p max), `High` (1080p max). Never upscales beyond source resolution.
- **Strict Max Size per Video (MB):** Uses conservative decimal MB (`1,000,000` bytes/MB), reserves container overhead and audio bitrate first, verifies actual output bytes on disk, retries with exact 2-pass `libx264` if needed, and reports infeasibility clearly instead of exceeding the cap.
- **GPU Acceleration + CPU Fallback:** Real 1-frame `256×144` `h264_nvenc` encode probe at startup (`NVIDIA_DRIVER_CAPABILITIES=video`). Any runtime GPU failure automatically falls back to CPU `libx264` without failing the job.
- **Live Progress & Cancellation:** Asynchronous jobs with Server-Sent Events (SSE), automatic reconnect, honest indeterminate bars when percentages aren't available, and process-group cancellation (`SIGTERM`/`SIGKILL`).
- **Retention & Cleanup:** Default **60-minute** retention with a 60-second background sweep. Active HTTP download streams repeatedly extend retention by +60 minutes (capped at `TYDL_MAX_RETENTION_MINUTES=240`) and are never deleted while streaming. Orphan directories are cleaned after restarts.
- **Security Hardening:** Non-root container (`1000:1000`), `read_only: true`, `cap_drop: [ALL]`, `no-new-privileges`, `noexec,nosuid,nodev` `/tmp` tmpfs, zero shell execution, `-protocol_whitelist file,pipe` on FFmpeg/ffprobe, strict URL & public-IP checks, trusted-proxy rate limiting, uniform `404` on invalid/missing tokens, CSP/HSTS/COOP/CORP/Permissions-Policy headers.

---

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `TYDL_BIND_ADDR` | `0.0.0.0:8080` | Server listen address |
| `TYDL_DATA_DIR` | `/data` | Persistent runtime root (SQLite, `jobs/`, `cache/`) |
| `TYDL_STATIC_DIR` | `/app/static` | Built Svelte + WASM static directory |
| `TYDL_MAX_CONCURRENT_JOBS` | `3` | Simultaneous executing jobs |
| `TYDL_MAX_QUEUED_JOBS` | `12` | Max queued jobs before `503` |
| `MAX_PARALLEL_DOWNLOADS` | `10` | Global simultaneous video downloads across all jobs |
| `MAX_PARALLEL_GPU_ENCODINGS` | `4` | Global simultaneous NVENC GPU encoding operations |
| `MAX_PARALLEL_CPU_ENCODINGS` | `3` | Global simultaneous CPU `libx264` encoding operations |
| `TYDL_MAX_LINKS_PER_REQUEST` | `25` | Max valid URLs accepted per submission |
| `TYDL_MAX_PLAYLIST_ITEMS` | `30` | Max items queued per playlist (never silently truncated) |
| `TYDL_MAX_TOTAL_ITEMS_PER_JOB` | `50` | Max total videos across all links/playlists in one job |
| `TYDL_MAX_SOURCE_FILESIZE_MB` | `2048` | `yt-dlp --max-filesize` cap per source video |
| `TYDL_JOB_TIMEOUT_SECONDS` | `1800` | Overall job execution timeout |
| `TYDL_ITEM_TIMEOUT_SECONDS` | `600` | Per-item download/encode timeout |
| `TYDL_MAX_DISK_USAGE_MB` | `8192` | Disk usage quota for `/data/jobs` |
| `TYDL_RATE_LIMIT_PER_MINUTE` | `12` | Per-IP job creation rate limit |
| `TYDL_RETENTION_MINUTES` | `60` | Base retention and active-stream extension step |
| `TYDL_MAX_RETENTION_MINUTES` | `240` | Hard absolute TTL ceiling from job creation |
| `TYDL_CLEANUP_INTERVAL_SECONDS` | `60` | Background cleanup sweep interval |
| `TYDL_TRUSTED_PROXIES` | RFC1918 + loopback | CIDRs trusted to supply `X-Forwarded-For` |
| `TYDL_ENABLE_GPU` | `true` | Enable startup `h264_nvenc` probe |
| `TYDL_PREFER_INVIDIOUS` | `true` | Probe optional Invidious API before `yt-dlp` |
| `TYDL_INVIDIOUS_INTERNAL_URL` | `http://invidious:3000` | Internal Docker Invidious endpoint |
| `TYDL_INVIDIOUS_PUBLIC_URL` | `https://youtube.kouskous.stream` | Public HTTPS Invidious fallback |
| `TYDL_INVIDIOUS_TIMEOUT_SECONDS` | `6` | Invidious request timeout |

---

## Persistent Data & Deployment

- **Git repository:** `/home/mrjay/Desktop/apps/myrepo/tiktokYoutubeDownloader`
- **Persistent runtime data (outside repo):** `/home/mrjay/Desktop/apps/tiktokYoutubeDownloader` (mounted to `/data`)
  - `/data/tydl.sqlite3` (job metadata & expiry timestamps)
  - `/data/jobs/<job-id>/` (temporary working & output files; auto-removed on expiry)
  - `/data/cache/` (writable `yt-dlp` cache for read-only container root)

### Build & Deploy via Portainer

```bash
./scripts/deploy.sh
```

For CPU-only environments (no NVIDIA runtime):

```bash
docker compose -f compose.yaml -f compose.cpu.yaml up -d
```

### Updating `yt-dlp` or FFmpeg

1. Update `ARG YTDLP_VERSION` and `ARG YTDLP_SHA256` in `Dockerfile` (verified against `SHA2-256SUMS` from official `yt-dlp` releases).
2. Re-run `./scripts/deploy.sh` to rebuild cleanly and redeploy through Portainer without editing running containers.

### Logs & Troubleshooting

```bash
docker logs -f tydl
curl -sS https://tydl.kouskous.stream/api/health
```

- **Invidious note (2026-12-26):** The host Invidious instance (`v2.20261114.0`) responds HTTP 200 to `/api/v1/stats`, but its `/api/v1/videos/:id` endpoint currently throws an upstream Crystal JSON exception returning empty HTTP 200 bodies. TYDL detects empty/invalid JSON automatically and falls back cleanly to `yt-dlp` with `--js-runtimes node`.
- **TikTok / YouTube limitations:** Private, login-only, age-gated, geo-restricted, or DRM-protected videos are rejected cleanly. Platform extractor changes may require bumping `YTDLP_VERSION`.

---

## Engineering & Design Reviews

- **ECC reviews & fixes:** See [docs/ECC-REVIEW.md](docs/ECC-REVIEW.md)
- **Impeccable design direction & visual audit:** See [DESIGN.md](DESIGN.md) and [docs/IMPECCABLE-REVIEW.md](docs/IMPECCABLE-REVIEW.md)
