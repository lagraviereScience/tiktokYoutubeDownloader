# syntax=docker/dockerfile:1.7

# ---------------------------------------------------------------------------
# Stage 0: Shared Rust base with wasm32 target and wasm-pack (cached once)
# ---------------------------------------------------------------------------
FROM rust:1-bookworm AS rust-base

WORKDIR /src

# Keep toolchain setup in its own stable layer (never invalidated by app edits)
RUN --mount=type=cache,id=tydl-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tydl-cargo-git,target=/usr/local/cargo/git \
    rustup target add wasm32-unknown-unknown && \
    cargo install wasm-pack --version 0.13.1 --locked

# ---------------------------------------------------------------------------
# Stage 1a (parallel): Compile tydl-server release binary + run unit tests
# Uses BuildKit target/registry caches so small Rust edits compile in seconds.
# ---------------------------------------------------------------------------
FROM rust-base AS server-builder

COPY Cargo.toml ./
COPY crates/tydl-core ./crates/tydl-core
COPY crates/tydl-server ./crates/tydl-server

# Dummy tydl-wasm manifest so workspace member resolution succeeds without
# invalidating server-builder when only frontend/WASM bindings change.
RUN mkdir -p crates/tydl-wasm/src && \
    printf '[package]\nname = "tydl-wasm"\nversion = "0.1.0"\nedition = "2021"\n' > crates/tydl-wasm/Cargo.toml && \
    printf '' > crates/tydl-wasm/src/lib.rs

RUN --mount=type=cache,id=tydl-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tydl-cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,id=tydl-server-target,target=/src/target \
    cargo test --package tydl-core --package tydl-server && \
    cargo build --release --package tydl-server && \
    mkdir -p /out && \
    cp /src/target/release/tydl-server /out/tydl-server

# ---------------------------------------------------------------------------
# Stage 1b (parallel): Build browser WASM bundle (ES module target for Vite)
# Runs concurrently with server-builder; untouched by tydl-server edits.
# ---------------------------------------------------------------------------
FROM rust-base AS wasm-builder

COPY Cargo.toml ./
COPY crates/tydl-core ./crates/tydl-core
COPY crates/tydl-wasm ./crates/tydl-wasm

# Dummy tydl-server manifest so workspace resolution succeeds without coupling
# WASM rebuilds to backend edits.
RUN mkdir -p crates/tydl-server/src && \
    printf '[package]\nname = "tydl-server"\nversion = "0.1.0"\nedition = "2021"\n' > crates/tydl-server/Cargo.toml && \
    printf 'fn main() {}\n' > crates/tydl-server/src/main.rs

RUN --mount=type=cache,id=tydl-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tydl-cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,id=tydl-wasm-target,target=/src/target \
    --mount=type=cache,id=tydl-wasm-pack-cache,target=/root/.cache/.wasm-pack \
    wasm-pack build crates/tydl-wasm \
      --target web \
      --release \
      --out-dir /out/wasm \
      --no-opt

# ---------------------------------------------------------------------------
# Stage 2: Build Svelte 5 + TypeScript frontend (cached npm cache mount)
# Runs in parallel with server-builder while waiting only for wasm-builder.
# ---------------------------------------------------------------------------
FROM node:22-alpine AS frontend-builder

WORKDIR /app/frontend
COPY frontend/package.json ./
RUN --mount=type=cache,id=tydl-npm-cache,target=/root/.npm \
    npm install --no-audit --no-fund --prefer-offline

COPY frontend ./
COPY --from=wasm-builder /out/wasm ./src/wasm

RUN npm run check && npm run build

# ---------------------------------------------------------------------------
# Stage 3a: Stable runtime OS packages (FFmpeg 7.x, Node.js, Python 3)
# Kept separate from YTDLP_VERSION so bumping yt-dlp never re-runs apt-get!
# ---------------------------------------------------------------------------
FROM debian:trixie-slim AS runtime-base

ENV DEBIAN_FRONTEND=noninteractive

RUN --mount=type=cache,id=tydl-apt-cache,target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=tydl-apt-lists,target=/var/lib/apt/lists,sharing=locked \
    rm -f /etc/apt/apt.conf.d/docker-clean && \
    apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates \
      ffmpeg \
      nodejs \
      python3

# Non-root user matching host UID/GID 1000 (mrjay) for clean bind-mount ownership
RUN groupadd --gid 1000 tydl && \
    useradd --uid 1000 --gid 1000 --create-home --home-dir /home/tydl --shell /usr/sbin/nologin tydl && \
    mkdir -p /app/static /data && \
    chown tydl:tydl /data

# ---------------------------------------------------------------------------
# Stage 4: Final lean hardened runtime image (curl-free, root-owned /app)
# Placed after stable runtime-base so bumping YTDLP_VERSION takes ~2 seconds!
# ---------------------------------------------------------------------------
FROM runtime-base AS runtime

ARG YTDLP_VERSION=2026.12.12
ARG YTDLP_SHA256=64dc23fcd1838b1c085d20b4e60c63add7d8847f93348f58f28dc91ddf9a07cf

ENV TYDL_BIND_ADDR=0.0.0.0:8080 \
    TYDL_DATA_DIR=/data \
    TYDL_STATIC_DIR=/app/static \
    NVIDIA_VISIBLE_DEVICES=all \
    NVIDIA_DRIVER_CAPABILITIES=video \
    PYTHONDONTWRITEBYTECODE=1 \
    RUST_LOG=tydl_server=info,tower_http=warn

# Download pinned official yt-dlp using python3 already in runtime-base (no curl/apt lock)
RUN python3 -c "import urllib.request; urllib.request.urlretrieve('https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/yt-dlp', '/usr/local/bin/yt-dlp')" \
    && echo "${YTDLP_SHA256}  /usr/local/bin/yt-dlp" | sha256sum -c - \
    && chmod 0755 /usr/local/bin/yt-dlp \
    && yt-dlp --version

COPY --from=server-builder --chown=root:root /out/tydl-server /app/tydl-server
COPY --from=frontend-builder --chown=root:root /app/frontend/dist /app/static
RUN chmod 0755 /app/tydl-server

USER 1000:1000
WORKDIR /app
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["/app/tydl-server", "--healthcheck"]

ENTRYPOINT ["/app/tydl-server"]
