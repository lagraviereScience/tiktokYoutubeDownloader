# TYDL — Product Truth

## Purpose
TYDL is a self-hosted, account-free web application that downloads videos from **TikTok** and **YouTube** (including full YouTube playlists), converts every output to broadly compatible **MP4 (H.264 + AAC, fast-start)**, optionally enforces a strict per-video maximum file size in MB, and automatically delivers the finished file (single MP4 or ZIP of individual MP4s) to the user's browser.

## Users & Context
- Personal and trusted public users pasting one or many links on desktop or mobile.
- Zero login, zero dashboard chrome, zero manual file browsing.
- Primary job: paste link(s) → choose quality (`Small` / `Normal` / `High`) and optional max MB → click **Download Now** → watch honest progress → receive download automatically.

## Core Requirements
- Accept single or multiple TikTok URLs, YouTube video/short URLs, YouTube playlist URLs, and Invidious links (`youtube.kouskous.stream`), separated by commas or newlines.
- Client-side Rust/WASM validation, deduplication, and size-budget hints with zero server round-trip delay.
- Quality presets (`Small`, `Normal`, `High`) that never upscale beyond source resolution.
- Optional strict **max size per video (MB)** enforced via audio-first bitrate allocation, real post-encode byte verification, and automatic re-encoding retries.
- Audio quality always prioritized over video resolution/quality when trade-offs are required.
- Hardware acceleration via **NVIDIA NVENC** when available inside Docker, with automatic silent fallback to **CPU `libx264`** and clear reporting of which encoder ran.
- Resilient **Invidious** integration (`http://invidious:3000` internal → `https://youtube.kouskous.stream` public) with seamless fallback to **yt-dlp**.
- Asynchronous job processing with live **Server-Sent Events (SSE)** progress reporting, reconnection after transient drops, and clean job cancellation.
- Single MP4 delivered directly; multiple MP4s delivered in one ZIP archive of separate sanitized MP4 files. Partial playlist failures never discard successful videos.
- **60-minute retention** with background cleanup and automatic repeated **+60-minute extension** while a download stream is actively in flight.

## Constraints
- Backend: Rust (`axum`, `tokio`, `rusqlite`).
- Frontend: Svelte 5 + TypeScript + Rust/WASM (`tydl-wasm`).
- Public URL: `https://tydl.kouskous.stream` behind existing Traefik (`websecure` + `myresolver`).
- Portainer stack name: `media_youtube_tiktok_download`.
- Persistent runtime data: `/home/mrjay/Desktop/apps/tiktokYoutubeDownloader` (outside Git repo).
- No DRM circumvention, no authentication bypass, no internal path or secret exposure.
