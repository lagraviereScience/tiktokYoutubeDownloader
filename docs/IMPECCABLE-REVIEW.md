# Impeccable Design & Visual Review Log

## 1. Visual Direction Established Before Coding
- **Mode:** Operate (single-purpose precision media transfer tool).
- **Palette (Restrained Daylight Ingest Sheet):** Cool archival stone ground (`#F3F4F1`), pure white working sheets (`#FFFFFF`), high-contrast slate ink (`#161A1F`), one committed **Signal Cobalt** accent (`#1D4ED8`), and semantic **Emerald** (`#047857`), **Amber** (`#B45309`), and **Crimson** (`#B91C1C`) strictly for real state.
- **Typography:** Self-hosted `Archivo` (display/wordmark), `Public Sans` (UI/body), and `JetBrains Mono` (tabular readouts, URLs, byte sizes, timers) — zero external CDN dependency.
- **Craft floor:** Zero eyebrow kickers, zero nested card soup, zero gradient text, zero neon glow halos, zero emoji icons (authored consistent `1.75px` stroke SVGs).

## 2. Static Detector Audit (`impeccable detect --json`)
- **Initial scan (`frontend/src`, `frontend/index.html`):** `[]` (0 findings).
- **Post-polish scan:** `[]` (0 findings).

## 3. Live Rendered Screenshot Review (`https://tydl.kouskous.stream`)
Captured via headless Chromium (`1440×900` desktop and `390×844` mobile) because local Chrome remote debugging was unavailable on this host.

### Strengths Verified Visually
- Crisp hierarchy, generous outer whitespace, sharp hairline borders, balanced `TYDL` geometric wordmark + real live `NVENC` / `MP4` readiness pills.
- Strong daylight readability, clear active state on the `Normal (720p max)` segmented button, clean footer with retention rule.

### Defects Found & Fixed in Polish Pass
1. **Desktop `OptionsBar` baseline mismatch:** `Video quality` segmented control and `Maximum size per video` input differed slightly in height, shifting helper captions by ~4px. **Fixed:** Locked both controls to exact `height: 52px` and unified label line-height (`1.35`).
2. **Desktop intro single-word orphan:** `"delivery."` wrapped alone on a third line. **Fixed:** Tightened phrasing and added `text-wrap: pretty` so the lead forms a balanced 2-line block.
3. **Mobile empty-state textarea scrollbar:** Long placeholder URLs wrapped to 6 lines on 390px screens, triggering a vertical scrollbar while empty. **Fixed:** Shortened placeholder examples and reduced mobile textarea font size to `0.78125rem` so all 3 lines sit cleanly with zero scrollbar.
4. **Disabled primary CTA contrast:** Slightly sharpened disabled button background/border/ink (`#e2e8f0` / `#cbd5e1` / `#475569`) against the white composer sheet.

## 4. Basic / Advanced Tabs Redesign Review (2026-12-26)
- **Direction:** Added a centered segmented `[ Basic | Advanced ]` tab selector (`ModeTabs.svelte`) above the Link Area using the established `#F8F9F7` track + white active tab + Cobalt border/ink grammar (`role="tablist"`, `aria-selected`, Arrow/Home/End keyboard navigation).
- **Basic tab (default):** Deliberately stripped to the Link Area and a prominent centered `Download Now` button (no quality controls, no max-size input, no playlist confirmation prompt, no intro paragraph).
- **Advanced tab:** Preserves the complete existing composer (`LinkArea`, `OptionsBar`, live WASM budget readout, `submit-meta` hint, `Download Now`) with shared reactive state (`rawInput`, `activeJob`, `activeToken`) so tab switches never clear URLs or interrupt active jobs.
- **Static detector (`impeccable detect --json --changed`):** `[]` (0 findings before and after polish fixes).
- **Live rendered inspection (`desktop-basic.png` 1440×900, `mobile-basic.png` 390×844):** Balanced vertical rhythm, legible `NVENC` / `MP4` readiness pills, crisp disabled CTA, full-width touch-friendly mobile tabs and submit button, zero overflow or clipping. Minor note: on `390×844`, the empty-state footer hint wraps to 2 lines above the `Paste` button; readable and non-blocking.

## 5. Light/Dark & 7-Color Theme System Visual Review (2026-12-26)
- **Palettes crafted (14 combinations):** `Light` and `Dark` × `Default` (Studio Stone/Cobalt), `Pink` (Dusty Rose/Berry), `Yellow` (Warm Ochre/Gold with dark ink), `Green` (Calm Botanical Forest), `Flash Green` (Vivid Neon Green with deep pine/black ink), `Blue` (Oceanic Cerulean), and `Violet` (Slate-Iris).
- **Theme selector placement:** Compact header trigger (`swatch dot` + Sun/Moon icon) beside `NVENC`/`MP4` pills, keeping the closed **Basic** landing page uncluttered and accessible from both Basic and Advanced modes.
- **Static detector (`impeccable detect --json --changed`):** `[]` (0 findings).
- **Live rendered CDP inspection (6 screenshots on `https://tydl.kouskous.stream`):** Inspected `Light + Default`, `Dark + Default` (open popover), `Dark + Flash Green` (Advanced with active CTA), `Light + Pink` (Advanced), `Light + Yellow` (Advanced), and `Mobile 390×844 Dark + Blue` (open popover).
- **Defect found & fixed:** `"Flash Green"` truncated (`"Flash Gre..."` on desktop / `"Flash Gr..."` on mobile) inside the initial `268px`/`248px` popover. **Fixed:** Widened popover to `300px` desktop / `292px` mobile with tighter swatch padding so all 7 theme names render cleanly in full. Also shortened the Basic empty-state footer hint so mobile sits on one tidy line.
