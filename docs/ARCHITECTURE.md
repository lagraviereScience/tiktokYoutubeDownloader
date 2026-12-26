# TYDL Architecture & Decisions

## Overview
TYDL is a three-crate Rust workspace paired with a Svelte 5 + TypeScript frontend:

```text
Browser (Svelte 5 + TypeScript + tydl-wasm)
   │  POST /api/jobs (JSON)
   │  GET  /api/jobs/{id}/events (SSE live progress + reconnect)
   │  GET  /api/jobs/{id}/download?token=... (MP4 or ZIP stream + retention tracking)
   │  POST /api/jobs/{id}/cancel?token=...
   │  POST /api/jobs/{id}/heartbeat?token=...
   ▼
Traefik (websecure / myresolver) ── tydl_ingress ──► tydl-server (Rust / Axum, non-root uid 1000)
                                                       ├── SQLite (WAL) in /data/tydl.sqlite3
                                                       ├── Job files in /data/jobs/<job_id>/
                                                       ├── Retention worker (60s sweep, +60m active extend)
                                                       ├── Subprocess pool: yt-dlp & ffmpeg (NVENC → libx264)
                                                       └── Optional Invidious client (invidious_ingress → public)
```

## Architecture Decision Records

### ADR-001: Shared Rust logic compiled to WASM (`tydl-core` + `tydl-wasm`)
- **Decision:** Keep URL parsing/validation, deduplication, filename sanitization, and audio-first size-budget math in `tydl-core`. Expose it to the frontend via `tydl-wasm` (`wasm-bindgen`) and reuse it natively inside `tydl-server`.
- **Rationale:** Guarantees 100% parity between instant client-side validation and authoritative backend validation without maintaining two diverging regex/math implementations.

### ADR-002: Invidious integration with automatic `yt-dlp` fallback
- **Decision:** Connect to the local Invidious container (`http://invidious:3000` on `invidious_ingress`) with fallback to `https://youtube.kouskous.stream`. Validate HTTP 200 AND non-empty parseable JSON with expected fields. On any failure (empty body, 404, timeout, schema mismatch), transparently fall back to `yt-dlp`.
- **Observation (2026-12-26):** Live probing against the host Invidious (`v2.20261114.0`) showed `/api/v1/stats` returns HTTP 200 JSON, while `/api/v1/videos/jNQXAC9IVRw` triggers an upstream Crystal JSON exception (`storyboards` hash mismatch) returning HTTP 200 with `content-length: 0`. Meanwhile `yt-dlp 2026.03.17` resolves YouTube and TikTok cleanly. Therefore `yt-dlp` is the authoritative download engine and Invidious acts strictly as a resilient optional metadata helper.

### ADR-003: Hardware-verified NVENC with automatic CPU fallback
- **Decision:** Run a real 1-frame `lavfi` test encode against `h264_nvenc` at server startup rather than trusting `ffmpeg -encoders` listing alone. If startup probe fails, mark `nvenc_available = false`. If a runtime NVENC encode fails for any video, immediately retry that video with `libx264` and record `encoder_used = "cpu_fallback"`.
- **Container strategy:** `compose.yaml` exposes the GPU using optional Docker runtime configuration (`deploy.resources.reservations.devices` with `driver: nvidia`), and `compose.cpu.yaml` documents zero-GPU startup. The binary itself never fails startup without a GPU.

### ADR-004: Strict audio-first file-size enforcement
- **Decision:**
  1. Treat `max_size_mb` in conservative decimal MB (`max_size_mb * 1_000_000` bytes) so outputs are guaranteed strictly ≤ the requested MB under both decimal (SI) and binary (MiB) reporting.
  2. Reserve container overhead (`4%` + `200 KB` moov safety margin).
  3. Always prioritize audio: copy compatible AAC audio when it fits cleanly inside the budget (leaving ≥ minimum video bitrate); otherwise transcode audio to AAC starting at `192 kbps` (stepping down to `160k → 128k → 96k → 64k → 48k` only if required to satisfy the hard cap, and warning clearly when audio is reduced).
  4. Verify actual encoded file size with `metadata().len()`. If it exceeds the hard cap, compute a tighter target bitrate proportional to `limit / actual * 0.90` and re-encode (up to 4 passes; retries prefer `libx264` 2-pass for exact rate control if NVENC overshoots).
  5. If the size is mathematically infeasible below floor (`audio 48 kbps + video 60 kbps`), fail that item with an explicit explanation instead of silently exceeding the cap.

### ADR-005: Retention and active download stream tracking
- **Decision:** Default retention is 60 minutes from job completion (or failure). Active HTTP download streams increment an atomic per-job counter guarded by an RAII `Drop` struct. While `active_downloads > 0`, the retention worker **never** deletes the job and automatically extends `expires_at` forward by +60 minutes repeatedly. Interrupted or finished streams immediately drop the guard and stop receiving extensions. Heartbeats from active download UI sessions also extend only when backed by an active/recent transfer token.

### ADR-006: Security posture for an unauthenticated public service
- **No shell execution:** Every `yt-dlp`, `ffmpeg`, and `ffprobe` call uses `tokio::process::Command::args([...])` with `kill_on_drop(true)`.
- **URL & SSRF defense:** Strict hostname allowlist for TikTok and YouTube (including `youtube.kouskous.stream` canonicalized to `https://www.youtube.com/...`). All backend HTTP requests (outside the explicitly configured Invidious client) reject private, loopback, link-local, multicast, and metadata IP ranges.
- **Unpredictable identifiers:** Job IDs are UUIDv4; download/cancel/heartbeat endpoints require a separate 32-byte hex cryptographic token.
- **Limits:** Configurable caps on concurrent jobs, concurrent FFmpeg processes, links per request, playlist entries, execution timeout, disk quota, and per-IP rate limiting.
- **Minimal logging:** Structured logs avoid dumping full user URLs or tokens; error messages sent to clients never expose filesystem paths, env vars, or stack traces.
