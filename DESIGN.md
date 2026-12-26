# TYDL — Design System

## Mode & Physical Scene
- **Mode:** Operate (single-purpose precision media transfer tool).
- **Physical Scene:** A clean daylight broadcast ingest sheet on a desk monitor or phone—crisp archival paper tone, dark slate ink, zero visual clutter, and unmistakable state signals during multi-minute video downloads.

## Color Strategy — Restrained
Neutral studio surfaces tinted subtly cool-stone, one committed **Signal Cobalt** action accent, and semantic ink roles used strictly for real state.

| Role | Token | Value | Usage |
|---|---|---|---|
| Canvas ground | `--color-bg` | `#F3F4F1` | Outer viewport ground |
| Surface | `--color-surface` | `#FFFFFF` | Primary input sheet, options rail, job ledger |
| Surface subtle | `--color-surface-subtle` | `#F8F9F7` | Table headers, secondary footer strips, inactive chips |
| Border | `--color-border` | `#D7DCE1` | Hairline structural separators (1px) |
| Border strong | `--color-border-strong` | `#B8C0C9` | Focused/active structural edges |
| Text primary | `--color-ink` | `#161A1F` | Headings, controls, primary labels (>15:1 on white) |
| Text secondary | `--color-ink-muted` | `#4E5866` | Hints, descriptions, metadata (>6.7:1 on white) |
| Text subtle | `--color-ink-subtle` | `#647080` | Placeholders, micro-labels (>4.7:1 on white) |
| Accent (Cobalt) | `--color-accent` | `#1D4ED8` | Primary `Download Now` button, active progress fill, focus ring |
| Accent hover | `--color-accent-hover` | `#1E40AF` | Hover/active state of primary action |
| Accent soft | `--color-accent-soft` | `#EFF4FF` | Selected segmented control fill, active row highlight |
| Success | `--color-ok` | `#047857` | Verified MP4, NVENC ready, completed badge |
| Success soft | `--color-ok-soft` | `#ECFDF5` | Completed/ready status tint |
| Warning | `--color-warn` | `#B45309` | CPU fallback notice, playlist limit warning, retries |
| Warning soft | `--color-warn-soft` | `#FFFBEB` | Warning banner tint |
| Danger | `--color-danger` | `#B91C1C` | Invalid URL, failed item, cancel action |
| Danger soft | `--color-danger-soft` | `#FEF2F2` | Error banner tint |

## Typography
Self-hosted clean fonts (loaded via `@fontsource` in Vite bundle — zero external CDN dependency):
- **Display / Brand:** `Archivo` (600, 700, tracking `-0.025em`) — crisp industrial grotesque.
- **UI & Body:** `Public Sans` (400, 500, 600) — high-legibility workhorse sans.
- **Data / Readout:** `JetBrains Mono` (400, 500, `tabular-nums`) — strictly for URLs, byte sizes, bitrates, durations, codec labels, and countdown timers.

Type scale:
- Wordmark: `1.0625rem` / `700`
- Page heading: `clamp(1.625rem, 3vw, 2.125rem)` / `700` / line-height `1.12`
- Body lead: `0.96875rem` / `400` / line-height `1.5`
- Control label: `0.8125rem` / `600`
- Metadata / hint: `0.78125rem` / `400`
- Tabular readout: `0.75rem–0.8125rem` / `500`

## Layout & Spacing
- Single centered workspace (`max-width: 820px`), `padding-inline: clamp(1rem, 4vw, 2rem)`.
- 4px base grid; tight grouping within controls (`8px–12px`), generous separation between major zones (`24px–32px`).
- Crisp `1px solid var(--color-border)` surfaces with subtle elevation only on the primary interactive sheet (`0 1px 2px rgba(22,26,31,0.04), 0 8px 24px -12px rgba(22,26,31,0.06)`).
- Radii: `12px` outer sheet, `8px` controls/inputs, `6px` badges/segmented items.
- **Refusals:** No kicker/eyebrow labels above headings, no nested card soup, no gradient text, no neon glow halos, no emoji/unicode glyphs for icons, no modals for routine actions.

## Components & States
- **Top header:** Compact wordmark (`TYDL` custom geometric SVG mark + name) on left; live readiness chips (`NVENC` / `CPU` + `Invidious` fallback/online) on right, populated directly from `/api/health`.
- **Link Area:** Full-width monospaced textarea (min-height `148px`), clean footer bar showing live WASM parse chips (TikTok count, YouTube count, Playlist count, duplicates skipped, invalid lines) plus `Paste` and `Clear` text buttons.
- **Options bar:** Balanced 2-column horizontal rail (stacks on `< 640px`):
  - Segmented radio control for **Video quality**: `Small` / `Normal` / `High` with subtle resolution subtitle.
  - Numeric **Max size per video** input with inline `MB` unit suffix and live WASM budget readout.
- **Download Now CTA:** High-contrast Signal Cobalt primary button with crisp download arrow SVG, live item count when valid links are present, clear disabled state when empty or invalid.
- **Job Progress Ledger:** Single bordered surface appearing smoothly (exponential ease-out) with:
  - Horizontal 7-stage progress track (compact stacked summary on mobile).
  - Overall progress bar (determinate or striped indeterminate when percentages are unavailable).
  - Honest encoder indicator (`NVENC GPU` or `CPU libx264 fallback`).
  - Individual video rows separated by `1px` hairlines: platform icon, title, stage badge, per-item bar, verified size (`8.4 / 9.0 MB`), audio mode (`copy` / `AAC 192k`), and inline error message when failed.
  - Retention countdown bar with automatic download trigger and explicit manual `Download MP4` / `Download ZIP` button.
- **Accessibility & Browser Surfaces:** `:focus-visible` 2px Cobalt ring with 2px offset, themed `::selection`, `caret-color`, `scrollbar-color`, `aria-live="polite"` status announcements, full keyboard navigation for segmented radios, `prefers-reduced-motion` respected.

## Motion
One authored transition grammar: crisp `cubic-bezier(0.22, 1, 0.36, 1)` (`180ms–320ms`) for sheet reveals, segmented thumb transitions, and progress width smoothing. Indeterminate progress uses a calm linear sweep that freezes gracefully under `prefers-reduced-motion`.
