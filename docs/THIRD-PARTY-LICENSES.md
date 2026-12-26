# Third-Party Software & Open-Source License Acknowledgements

**Last verified:** 2026-12-26  
**Machine-readable CycloneDX 1.5 SBOM (all 528 components):** [sbom.cdx.json](sbom.cdx.json)

TYDL's own application code is licensed under the **MIT License** (see `Cargo.toml`). The components below are independent third-party open-source projects distributed alongside or used to build and run TYDL. All upstream copyrights and license terms remain with their respective authors and communities.

---

## 1. Special Licensing Analysis: FFmpeg (Deployed Build)

Inspected directly inside the live container (`docker exec tydl ffmpeg -version` and `/usr/share/doc/ffmpeg/copyright`):

- **Exact version:** `ffmpeg 7:7.1.6-0+deb13u1` (Debian 13 *Trixie*, `amd64`, default `libavcodec61` / `libavfilter10` packages — not `-extra`)
- **Build flags:** `--enable-gpl` is **enabled** (`--enable-libx264`, `--enable-libx265`, `--enable-libvidstab`, `--enable-libxvid`, `--enable-libcdio`, `--enable-libdvdnav`, `--enable-libdvdread`, `--enable-frei0r`, `--enable-librubberband`, etc.).
- **Non-free components:** `--enable-nonfree` is **NOT enabled** (the binary is redistributable).
- **Effective license:** Upstream FFmpeg is `LGPL-2.1-or-later`, with optional GPL components compiled in (`GPL-2.0-or-later`). Because this Debian build links GNU `libcdio` (`libcdio19t64`, `libcdio-cdda2t64`, `libcdio-paranoia2t64`, `GPL-3.0-or-later`) via `--enable-libcdio`, the complete binary should conservatively be treated as **`GPL-3.0-or-later`** (matching Debian's copyright documentation noting GPLv2+ core / GPLv3+ optional components).
- **TYDL integration boundary:** TYDL invokes `ffmpeg` and `ffprobe` strictly as separate external subprocesses (`std::process`/`tokio::process::Command`) and does **not** statically or dynamically link FFmpeg libraries into `tydl-server`.
- **Distribution obligations:** If redistributing the Docker image containing Debian's `ffmpeg` binary, preserve Debian's `/usr/share/doc/*/copyright` notices and comply with GPL-3.0 source-offer obligations (Debian provides corresponding source packages via `apt-src` / `https://deb.debian.org/`).

---

## 2. Principal Software Inventory

### Programming Languages & Toolchains
| Software | Version | Purpose | Official Website | License (SPDX) | License Text | Usage |
|---|---|---|---|---|---|---|
| Rust | 1.82+ (container `rust:1-bookworm`) | Backend & WASM language | https://www.rust-lang.org/ | `MIT OR Apache-2.0` | https://github.com/rust-lang/rust/blob/master/LICENSE-MIT | Build & runtime |
| WebAssembly | Core spec 2.0 | Browser-side validation runtime | https://webassembly.org/ | W3C Software & Document License | https://www.w3.org/copyright/software-license-2023/ | Runtime target |
| Node.js | `20.19.2+dfsg-1+deb13u3` | JS runtime for `yt-dlp` extraction & Vite build | https://nodejs.org/ | `MIT` | https://github.com/nodejs/node/blob/v20.19.2/LICENSE | Runtime & build |
| Python | `3.13.5-1` | Runtime for `yt-dlp` executable | https://www.python.org/ | `PSF-2.0` | https://docs.python.org/3.13/license.html | Runtime |
| TypeScript | `5.7.0` | Frontend static typing | https://www.typescriptlang.org/ | `Apache-2.0` | https://github.com/microsoft/TypeScript/blob/main/LICENSE.txt | Dev / build |

### Video, Audio & Media Tools
| Software | Version | Purpose | Official Website | License (SPDX) | License Text | Usage |
|---|---|---|---|---|---|---|
| yt-dlp | `2026.12.12` | Video/playlist extraction & downloading | https://github.com/yt-dlp/yt-dlp | `Unlicense` | https://github.com/yt-dlp/yt-dlp/blob/2026.12.12/LICENSE | Bundled binary |
| FFmpeg | `7:7.1.6-0+deb13u1` | MP4 remux, transcode, NVENC & `libx264` | https://ffmpeg.org/ | `GPL-3.0-or-later` (eff.) | https://www.gnu.org/licenses/gpl-3.0.html | Bundled binary |
| x264 (`libx264-164`) | `2:0.164.3108+git31e19f9-2+b1` | CPU H.264 encoder fallback | https://www.videolan.org/developers/x264.html | `GPL-2.0-or-later` | https://www.gnu.org/licenses/old-licenses/gpl-2.0.html | Runtime library (via FFmpeg) |
| SVT-AV1 / libaom / libvpx / libopus / libjxl | Debian Trixie versions | Codec decoding/support via FFmpeg | https://www.debian.org/ | BSD variants (`BSD-2-Clause` / `BSD-3-Clause` / `BSD-3-Clause-Clear`) | `/usr/share/doc/*/copyright` in image | Runtime libraries |

### Frontend Frameworks, Build Tools & Self-Hosted Fonts
| Software | Version | Purpose | Official Website | License (SPDX) | License Text | Usage |
|---|---|---|---|---|---|---|
| Svelte | `5.20.0` | Reactive frontend UI framework | https://svelte.dev/ | `MIT` | https://github.com/sveltejs/svelte/blob/main/LICENSE.md | Build / compiled runtime |
| Vite | `6.2.0` | Frontend bundler | https://vite.dev/ | `MIT` | https://github.com/vitejs/vite/blob/main/LICENSE | Dev / build |
| `@sveltejs/vite-plugin-svelte` | `5.0.0` | Vite integration for Svelte | https://github.com/sveltejs/vite-plugin-svelte | `MIT` | https://github.com/sveltejs/vite-plugin-svelte/blob/main/LICENSE | Dev / build |
| `svelte-check` | `4.1.0` | Type & template checker | https://github.com/sveltejs/language-tools | `MIT` | https://github.com/sveltejs/language-tools/blob/master/LICENSE | Dev / build |
| `wasm-pack` | `0.13.1` | Compiles `tydl-wasm` to ES module | https://rustwasm.github.io/wasm-pack/ | `MIT OR Apache-2.0` | https://github.com/rustwasm/wasm-pack/blob/master/LICENSE-MIT | Build tool |
| `@fontsource/archivo` | `5.1.0` | Self-hosted display font | https://fontsource.org/fonts/archivo | `OFL-1.1` | https://github.com/fontsource/font-files/blob/main/fonts/google/archivo/LICENSE | Bundled webfont |
| `@fontsource/public-sans` | `5.1.0` | Self-hosted UI font | https://fontsource.org/fonts/public-sans | `OFL-1.1` | https://github.com/fontsource/font-files/blob/main/fonts/google/public-sans/LICENSE | Bundled webfont |
| `@fontsource/jetbrains-mono` | `5.1.0` | Self-hosted monospace font | https://fontsource.org/fonts/jetbrains-mono | `OFL-1.1` | https://github.com/fontsource/font-files/blob/main/fonts/google/jetbrains-mono/LICENSE | Bundled webfont |

### Direct Backend Rust Crates (from `cargo metadata`)
| Crate | Version | Purpose | Official Repository | License (SPDX) | License Text | Usage |
|---|---|---|---|---|---|---|
| `axum` | `0.8.9` | Async HTTP & SSE web framework | https://github.com/tokio-rs/axum | `MIT` | https://github.com/tokio-rs/axum/blob/main/LICENSE | Runtime |
| `tokio` | `1.55.0` | Async runtime & semaphores | https://github.com/tokio-rs/tokio | `MIT` | https://github.com/tokio-rs/tokio/blob/master/LICENSE | Runtime |
| `tokio-util` | `0.7.20` | Cancellation tokens & IO streams | https://github.com/tokio-rs/tokio | `MIT` | https://github.com/tokio-rs/tokio/blob/master/LICENSE | Runtime |
| `rusqlite` | `0.32.1` | Embedded SQLite (bundled) | https://github.com/rusqlite/rusqlite | `MIT` | https://github.com/rusqlite/rusqlite/blob/master/LICENSE | Runtime |
| `reqwest` | `0.12.28` | HTTP client (Invidious & healthcheck) | https://github.com/seanmonstar/reqwest | `MIT OR Apache-2.0` | https://github.com/seanmonstar/reqwest/blob/master/LICENSE-MIT | Runtime |
| `serde` | `1.0.230` | Serialization framework | https://github.com/serde-rs/serde | `MIT OR Apache-2.0` | https://github.com/serde-rs/serde/blob/master/LICENSE-MIT | Runtime |
| `serde_json` | `1.0.157` | JSON encoding/decoding | https://github.com/serde-rs/json | `MIT OR Apache-2.0` | https://github.com/serde-rs/json/blob/master/LICENSE-MIT | Runtime |
| `thiserror` | `2.0.24` | Structured error derivation | https://github.com/dtolnay/thiserror | `MIT OR Apache-2.0` | https://github.com/dtolnay/thiserror/blob/master/LICENSE-MIT | Runtime |
| `url` | `2.5.9` | WHATWG URL parser/validator | https://github.com/servo/rust-url | `MIT OR Apache-2.0` | https://github.com/servo/rust-url/blob/main/LICENSE-MIT | Runtime |
| `uuid` | `1.30.0` | Random v4 job identifiers | https://github.com/uuid-rs/uuid | `Apache-2.0 OR MIT` | https://github.com/uuid-rs/uuid/blob/main/LICENSE-MIT | Runtime |
| `zip` | `2.6.1` | Multi-video ZIP64 packager | https://github.com/zip-rs/zip2 | `MIT` | https://github.com/zip-rs/zip2/blob/master/LICENSE | Runtime |
| `chrono` | `0.4.46` | Retention timestamps | https://github.com/chronotope/chrono | `MIT OR Apache-2.0` | https://github.com/chronotope/chrono/blob/main/LICENSE.txt | Runtime |
| `bytes` | `1.12.2` | Byte buffer utilities | https://github.com/tokio-rs/bytes | `MIT` | https://github.com/tokio-rs/bytes/blob/master/LICENSE | Runtime |
| `futures-util` | `0.3.34` | Stream combinators | https://github.com/rust-lang/futures-rs | `MIT OR Apache-2.0` | https://github.com/rust-lang/futures-rs/blob/master/LICENSE-MIT | Runtime |
| `rand` | `0.8.8` / `0.10.5` | CSPRNG download tokens | https://github.com/rust-random/rand | `MIT OR Apache-2.0` | https://github.com/rust-random/rand/blob/master/LICENSE-MIT | Runtime |
| `tower` | `0.5.3` | Middleware traits | https://github.com/tower-rs/tower | `MIT` | https://github.com/tower-rs/tower/blob/master/LICENSE | Runtime |
| `tower-http` | `0.6.11` | Static serving, security headers, limits | https://github.com/tower-rs/tower-http | `MIT` | https://github.com/tower-rs/tower-http/blob/master/LICENSE | Runtime |
| `tracing` | `0.1.45` | Structured logging facade | https://github.com/tokio-rs/tracing | `MIT` | https://github.com/tokio-rs/tracing/blob/master/LICENSE | Runtime |
| `tracing-subscriber` | `0.3.24` | Log formatting & filtering | https://github.com/tokio-rs/tracing | `MIT` | https://github.com/tokio-rs/tracing/blob/master/LICENSE | Runtime |
| `libc` | `0.2.192` | Unix process-group termination | https://github.com/rust-lang/libc | `MIT OR Apache-2.0` | https://github.com/rust-lang/libc/blob/main/LICENSE-MIT | Runtime |
| `wasm-bindgen` | `0.2.131` | Rust↔JS WASM bindings | https://github.com/wasm-bindgen/wasm-bindgen | `MIT OR Apache-2.0` | https://github.com/wasm-bindgen/wasm-bindgen/blob/main/LICENSE-MIT | Build / WASM |

### Infrastructure & Runtime OS
- **Base image:** `debian:trixie-slim` (`Debian GNU/Linux 13.8`, 312 installed packages; full list with versions in [sbom.cdx.json](sbom.cdx.json); copyright notices preserved under `/usr/share/doc/*/copyright`).
- **Build images:** `rust:1-bookworm`, `node:22-alpine`.
- **Reverse proxy & security (host infrastructure, outside TYDL image):** Traefik (`MIT`), CrowdSec bouncer (`MIT`).

---

## 3. Dependency License Summary (203 Direct + Transitive Rust Crates)
*(Note: The 528 entries in `sbom.cdx.json` cover 525 unique components — `ffmpeg`, `nodejs`, and `python3` appear both as bundled application entries and as Debian OS package entries.)*
- `MIT OR Apache-2.0`: 115 crates
- `MIT`: 35 crates
- `Unicode-3.0`: 18 crates
- `Apache-2.0 OR MIT`: 11 crates
- `MIT/Apache-2.0`: 5 crates
- `Unlicense OR MIT`, `Apache-2.0 OR ISC OR MIT`, `ISC`: 2 crates each
- Remaining permissive licenses (full list in [sbom.cdx.json](sbom.cdx.json))

All direct and transitive Cargo crates used by `tydl-server` and `tydl-wasm` are permissive and compatible with TYDL's MIT-licensed code; `ffmpeg` (GPL-3.0-or-later effective) is executed only as an external process boundary.
