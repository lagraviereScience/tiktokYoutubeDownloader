# TYDL — WCAG 2.2 Accessibility Audit & Remediation Report

**Audit Date:** 2026-12-27  
**Target Standard:** [W3C WCAG 2.2 Level AA](https://www.w3.org/TR/WCAG22/) (with selected Level AAA enhancements)  
**Production URL:** `https://tydl.kouskous.stream`  
**Rollback Tag:** `pre-tydl-a11y-audit` (`796db19`)

---

## 1. Conformance Status Summary

**Status: Partial conformance (automated & keyboard/AX-tree verified; interactive screen-reader speech testing pending).**

Formal WCAG 2.2 Level AA conformance is **not** claimed until:
1. Interactive screen-reader speech testing is completed with NVDA, JAWS, VoiceOver, and/or Orca (this server environment runs headless `tty` without X11/Wayland display).
2. Operator placeholder contact details (`[OPERATOR NAME]`, `[PRIVACY CONTACT EMAIL]`, `[ACCESSIBILITY CONTACT EMAIL]`) in `PrivacyLegalView.svelte` are replaced by the site owner.

---

## 2. Audit Scope & W3C Resources Consulted

### W3C WAI References
- [W3C WAI Overview](https://www.w3.org/WAI/)
- [WCAG 2.2 Official Recommendation](https://www.w3.org/TR/WCAG22/) & [Quick Reference](https://www.w3.org/WAI/WCAG22/quickref/)
- [WCAG 2.2 Understanding](https://www.w3.org/WAI/WCAG22/Understanding/) & [Techniques](https://www.w3.org/WAI/WCAG22/Techniques/)
- [WAI-ARIA Authoring Practices Guide (APG)](https://www.w3.org/WAI/ARIA/apg/) — Tabs, Switch, Radio Group, Dialog/Disclosure, Progressbar, Live Regions (`status`/`alert`)
- [WAI Tutorials](https://www.w3.org/WAI/tutorials/) — Page Structure, Headings, Forms, Tables
- [WCAG-EM Methodology](https://www.w3.org/WAI/test-evaluate/conformance/wcag-em/) & [Easy Checks](https://www.w3.org/WAI/test-evaluate/preliminary/)

### Components & States Audited
- **Shell & Global:** `frontend/index.html`, `src/app.css`, `src/themes.css`, `src/App.svelte`, `src/lib/theme.ts`, `src/lib/api.ts`, `src/lib/wasm.ts`, `src/lib/icons.ts`
- **Core Views:** Basic mode, Advanced mode, Privacy & Legal (incl. Accessibility Statement & 7 data tables), Download Progress & Results
- **Interactive Controls:** `ModeTabs.svelte`, `LinkArea.svelte`, `AudioOnlyToggle.svelte`, `OptionsBar.svelte`, `ThemeSelector.svelte`, `ProgressView.svelte`
- **States:** Empty, Audio Only OFF/ON, invalid URL, invalid max-size (`0` / `badInput`), Theme popover open/closed, Cancel/Reset, direct-link ready/expired, server fallback, Light & Dark × 7 Color Themes (**14 palettes**), 320 CSS px reflow (400% zoom), WCAG 1.4.12 text spacing, `prefers-reduced-motion`, `forced-colors: active`.

---

## 3. Issues Identified & Implemented Fixes

### P0 — Critical Blockers
| ID | Issue | WCAG 2.2 | Fix Implemented |
|---|---|---|---|
| P0-1 | Anonymous `<div>` progress bars lacking `role="progressbar"`, `aria-valuemin/max/now/valuetext` | 4.1.2 (A), 1.3.1 (A) | Added full progressbar semantics (omitting `aria-valuenow` when indeterminate) on overall and per-item bars in `ProgressView.svelte`. |
| P0-2 | All 7 data tables in `PrivacyLegalView.svelte` lacked `<caption>`, `scope="col"`, `scope="row"`, and keyboard-scrollable containers | 1.3.1 (A), 2.1.1 (A) | Added `<caption>` (`sr-only`), `scope="col"` on all `<th>`, `scope="row"` on row headers, and `role="region" tabindex="0"` wrappers. |
| P0-3 | Focus loss across 6 navigation/state flows (open/close Legal, Submit, Cancel, Reset, Clear, Jump nav) | 2.4.3 (A) | Implemented explicit focus transfer & restoration in `App.svelte`, `LinkArea.svelte`, `ProgressView.svelte`, and `PrivacyLegalView.svelte`. |
| P0-4 | `outline: none` on `<textarea>` and `#tydl-max-size` relied on translucent `box-shadow` (fails High Contrast & Focus Appearance) | 2.4.7 (AA), 2.4.13 (AAA) | Replaced with crisp `2px solid var(--color-focus); outline-offset: 2px;` using `:has(...:focus-visible)` and `Highlight` under `forced-colors: active`. |
| P0-5 | Zero `@media (forced-colors: active)` support for switches, progress bars, tabs, radios, swatches, and active states | 1.4.1 (A), 1.4.11 (AA) | Added comprehensive forced-colors rules across `app.css`, `AudioOnlyToggle`, `ModeTabs`, `OptionsBar`, `ThemeSelector`, `ProgressView`, and `PrivacyLegalView`. |

### P1 — Major Issues
| ID | Issue | WCAG 2.2 | Fix Implemented |
|---|---|---|---|
| P1-1 | Missing skip-to-content link and `<main id="main-content">` | 2.4.1 (A) | Added `.skip-link` (visible on `:focus-visible`) and `main#main-content[tabindex="-1"]`. |
| P1-2 | `document.title` stayed static when navigating to Privacy & Legal | 2.4.2 (A) | Added reactive `$effect` toggling `"Privacy & Legal — TYDL"` vs `"TYDL — TikTok & YouTube Downloader"`. |
| P1-3 | `--color-border-strong` failed 3:1 non-text contrast in all 14 themes (28 failures: 1.75:1–2.54:1) | 1.4.11 (AA) | Added `--color-control-border` and tuned `--color-border-strong` + `--color-progress-stripe` across all 14 palettes (**0/392 failures**). |
| P1-4 | `LinkArea` missing `aria-invalid`, unlinked error list, unthrottled live summary | 3.3.1 (A), 4.1.3 (AA) | Added `aria-required`, `aria-invalid`, static `#link-hint`, linked `#link-invalid-list`, and 500ms debounced `role="status"` announcer. |
| P1-5 | `OptionsBar` max-size errors overwrote hint, ignored `badInput`, and clipped at fixed `height: 52px` | 3.3.1 (A), 1.4.4 (AA), 1.4.12 (AA) | Separated `#max-size-error` from `#max-size-hint`, added `badInput` tracking, switched `.size-input-wrap` to `min-height: 52px; height: auto;`. |
| P1-6 | `ProgressView` live region spammed every item update and omitted failures/warnings/reconnect/auto-download/expiry | 4.1.3 (AA) | Built milestone-based `role="status"` announcer resetting cleanly per `job.id`. |
| P1-7 | Stepper lacked `aria-current="step"` and non-color state text | 1.3.1 (A), 1.4.1 (A) | Added `aria-current="step"` and `sr-only` `(completed)`/`(current step)`/`(upcoming)` labels (omitted on failed/cancelled jobs). |
| P1-8 | 61 external links in `PrivacyLegalView` & direct link in `ProgressView` lacked `(opens in a new tab)` / license disambiguation | 2.4.4 (A), 2.4.9 (AAA) | Added `sr-only` `(opens in a new tab)` and `license for <Name>` text; ensured `rel="noopener noreferrer"`. |
| P1-9 | `AudioOnlyToggle` nested description inside `<label>` (double-announced) and left disabled `<select>` unexplained | 4.1.2 (A), 3.3.2 (A) | Decoupled `<p id={descId}>` outside `<label>`, added `sr-only` hint linked via `aria-describedby` when disabled. |
| P1-10 | `OptionsBar` duplicate `<fieldset><legend>` + `role="radiogroup"` name, glued radio text, unlinked note | 1.3.1 (A), 4.1.2 (A) | Removed duplicate fieldset/legend, added comma separator span, linked `aria-describedby="tydl-quality-note"`. |
| P1-11 | Submit button used native `disabled` (unreachable by Tab / blocked error hints) | 2.1.1 (A), 3.3.1 (A) | Switched to `aria-disabled={!canSubmit || undefined}` with `aria-describedby="tydl-submit-reason"` and guarded `handleSubmit`. |
| P1-12 | Prohibited `aria-label` on generic `<div>` (`.readiness`, `.theme-popover`) | 4.1.2 (A) | Split server pills into `role="status"`; gave popover `role="dialog" aria-modal="false"` and trigger `aria-haspopup="dialog"`. |
| P1-13 | 6 JS `scrollIntoView`/`scrollTo` calls ignored `prefers-reduced-motion` | 2.3.3 (AAA) | Added shared `preferredScrollBehavior()` helper in `theme.ts`. |

### P2 & ECC Review Fixes
- Fixed `ModeTabs` `ArrowLeft` wrap direction, `disabled` keydown guard, dedicated panel IDs (`tydl-panel-basic` / `tydl-panel-advanced`), and non-color active bottom bar.
- Fixed `themes.css` inheritance bug where non-default light/dark themes inherited blue `--color-accent-strong` / `--color-primary-border`.
- Fixed `ThemeSelector` swatch checkmarks to use explicit per-option `lightContrast`/`darkContrast`, allowed swatch label wrapping, guarded `event.isComposing`, and used `--ring-hint` CSS custom property for forced-colors override.
- Fixed `PrivacyLegalView` `IntersectionObserver` bottom/exit handling, `aria-current="location"` on jump nav, full-padding `<summary>` target, `currentColor` link underlines, `<time datetime>`, and FFmpeg double-asterisk (`**`).
- Fixed ECC `typescript-reviewer` findings: reset `maxSizeBadInput` when leaving Advanced mode, checked `res.ok` in `api.ts:cancelJob`, queued `pendingCancelFocus` after SSE cancellation, converted `ProgressView` `$effect` trackers to non-`$state` variables with `job.id` reset, removed duplicate `aria-errormessage` + `aria-describedby` references, cleared `LinkArea` `summaryTimer` on unmount/clear, fixed `closeLegalView(returnTo)` scroll/focus pairing, guarded `submitting` double-submit, added `disposed` check in `App.svelte` async `onMount`, and extended `prefers-reduced-motion` + `forced-colors` coverage (incl. disabled switch & coarse-pointer 44 px footer links).
- Removed destructive `0.01ms` global reduced-motion kill in `app.css`, changed `html { font-size: 16px }` → `100%`, and included `select` in font reset.

---

## 4. Automated & Manual Verification Results

- **Repeatable Script:** `scripts/a11y_audit.py` (wired to `npm run test:a11y` in `frontend/package.json` with `axe-core` in `devDependencies`).
- **Contrast Matrix:** **392 / 392 checks passing (0 failures)** across all 14 Light/Dark × Color Theme palettes (text ≥ 4.5:1, UI borders/focus/progress ≥ 3:1).
- **`axe-core 4.14.1` (`wcag2a`, `wcag2aa`, `wcag21a`, `wcag21aa`, `wcag22aa`):** **21 / 21 runs passing, 0 violations** across Basic, Basic Audio On, Theme Popover Open, Advanced, Advanced Errors, Advanced Audio On, all 14 theme combos, and Privacy & Legal (1 `incomplete` manual-check flag on Privacy & Legal `color-contrast`, verified manually with clean contrast).
- **Chromium AX Tree (`Accessibility.getFullAXTree`):** Verified `banner`, `main`, `contentinfo`, `status`, `tablist`, `tabpanel`, `tab`, `combobox`, `radiogroup`, `switch`, `radio` roles and accessible names.
- **Keyboard & Focus Verification (CDP):** `ArrowRight` tab switch, `Escape` popover close returning focus to trigger, `Clear` returning focus to `#tydl-link-input`, opening Legal focusing `#legal-heading`, closing Legal returning focus to footer link — all passed.
- **Reflow & Text Spacing:** 320 CSS px viewport (400% zoom of 1280 px) and WCAG 1.4.12 text spacing (`line-height: 1.5`, `letter-spacing: 0.12em`, `word-spacing: 0.16em`, `p margin-bottom: 2em`) — **0 horizontal overflow** across Basic, Advanced, and Privacy & Legal.
- **Visual Review (Impeccable):** Inspected screenshots of Basic Light+Default, Theme Popover, Advanced Errors, Light+Yellow, Dark+Flash Green, Dark+Violet, and Privacy & Legal.

---

## 5. Assistive Technologies Tested vs. Not Tested

| Tool / Environment | Status | Notes |
|---|---|---|
| Headless Chromium (CDP + `axe-core 4.14.1` + AXTree) | **Tested** | All automated, keyboard, reflow, and text-spacing checks |
| Node sRGB Contrast Matrix (392 checks) | **Tested** | 0 failures across 14 Light/Dark × Color Theme palettes |
| Orca 48.1 (AT-SPI2 2.56.2) | **Not tested (interactive)** | Installed on host, but headless `tty` session has no X11/Wayland display |
| NVDA / JAWS / VoiceOver | **Not tested** | Not available in this Linux server environment |

---

## 6. Remaining Limitations & Recommendations

1. Run interactive screen-reader passes (NVDA + Firefox/Chrome, VoiceOver + Safari, Orca + Firefox) on live downloads, playlists, errors, and theme changes.
2. Replace operator contact placeholders in `PrivacyLegalView.svelte` (`[OPERATOR NAME]`, `[PRIVACY CONTACT EMAIL]`, `[ACCESSIBILITY CONTACT EMAIL]`).
3. Keep `scripts/a11y_audit.py` running before major UI releases (`npm run test:a11y`).
4. Consider splitting `App.svelte` and `ProgressView.svelte` under the 800-line soft maintainability ceiling in a future refactor.
