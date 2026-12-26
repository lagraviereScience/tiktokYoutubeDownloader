# syntax=docker/dockerfile:1.7

# ---------------------------------------------------------------------------
# Stage 1: Build Rust server binary + WASM module + run Rust unit tests
# ---------------------------------------------------------------------------
FROM rust:1-bookworm AS rust-builder

WORKDIR /src

# Install wasm32 target and wasm-pack (cached layer)
RUN rustup target add wasm32-unknown-unknown && \
    cargo install wasm-pack --version 0.13.1 --locked

# Copy workspace manifests and source
COPY Cargo.toml ./
COPY crates ./crates

# Run core & server unit tests before producing release artifacts
RUN cargo test --workspace --exclude tydl-wasm

# Build release backend binary
RUN cargo build --release --package tydl-server

# Build browser WASM bundle (ES module target for Vite)
RUN wasm-pack build crates/tydl-wasm \
    --target web \
    --release \
    --out-dir /out/wasm \
    --no-opt

# ---------------------------------------------------------------------------
# Stage 2: Build Svelte 5 + TypeScript frontend with compiled WASM module
# ---------------------------------------------------------------------------
FROM node:22-alpine AS frontend-builder

WORKDIR /app/frontend
COPY frontend/package.json ./
RUN npm install --no-audit --no-fund

COPY frontend ./
COPY --from=rust-builder /out/wasm ./src/wasm

RUN npm run check && npm run build

# ---------------------------------------------------------------------------
# Stage 3: Lean hardened runtime image (Debian Trixie: FFmpeg 7.x + NVENC/libx264)
# ---------------------------------------------------------------------------
FROM debian:trixie-slim AS runtime

ARG YTDLP_VERSION=2026.12.12
ARG YTDLP_SHA256=64dc23fcd1838b1c085d20b4e60c63add7d8847f93348f58f28dc91ddf9a07cf

ENV DEBIAN_FRONTEND=noninteractive \
    TYDL_BIND_ADDR=0.0.0.0:8080 \
    TYDL_DATA_DIR=/data \
    TYDL_STATIC_DIR=/app/static \
    NVIDIA_VISIBLE_DEVICES=all \
    NVIDIA_DRIVER_CAPABILITIES=video \
    PYTHONDONTWRITEBYTECODE=1 \
    RUST_LOG=tydl_server=info,tower_http=warn

RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      ffmpeg \
      nodejs \
      python3 \
    && curl -fsSL "https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp" \
      -o /usr/local/bin/yt-dlp \
    && echo "${YTDLP_SHA256}  /usr/local/bin/yt-dlp" | sha256sum -c - \
    && chmod 0755 /usr/local/bin/yt-dlp \
    && yt-dlp --version \
    && apt-get purge -y --auto-remove curl \
    && rm -rf /var/lib/apt/lists/*

# Non-root user matching host UID/GID 1000 (mrjay) for clean bind-mount ownership
RUN groupadd --gid 1000 tydl && \
    useradd --uid 1000 --gid 1000 --create-home --home-dir /home/tydl --shell /usr/sbin/nologin tydl && \
    mkdir -p /app/static /data && \
    chown tydl:tydl /data

# Keep application binaries and static assets root-owned and non-writable by UID 1000
COPY --from=rust-builder --chown=root:root /src/target/release/tydl-server /app/tydl-server
COPY --from=frontend-builder --chown=root:root /app/frontend/dist /app/static
RUN chmod 0755 /app/tydl-server

USER 1000:1000
WORKDIR /app
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["/app/tydl-server", "--healthcheck"]

ENTRYPOINT ["/app/tydl-server"]
