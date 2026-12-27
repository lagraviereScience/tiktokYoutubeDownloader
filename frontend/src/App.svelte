<script lang="ts">
  import { onMount, onDestroy, tick } from 'svelte';
  import AudioOnlyToggle from './lib/AudioOnlyToggle.svelte';
  import LinkArea from './lib/LinkArea.svelte';
  import ModeTabs, { type InterfaceMode } from './lib/ModeTabs.svelte';
  import OptionsBar from './lib/OptionsBar.svelte';
  import PrivacyLegalView from './lib/PrivacyLegalView.svelte';
  import ProgressView from './lib/ProgressView.svelte';
  import ThemeSelector from './lib/ThemeSelector.svelte';
  import {
    applyTheme,
    getSystemAppearanceMode,
    loadStoredAppearanceMode,
    loadStoredColorTheme,
    preferredScrollBehavior,
    saveAppearanceMode,
    saveColorTheme,
    subscribeSystemAppearance,
    type AppearanceMode,
    type ColorThemeId
  } from './lib/theme';
  import {
    buildDirectDownloadUrl,
    buildDownloadUrl,
    cancelJob,
    clearActiveJob,
    createJob,
    fetchHealth,
    fetchJob,
    loadActiveJob,
    requestServerFallback,
    saveActiveJob,
    sendHeartbeat,
    subscribeJobEvents
  } from './lib/api';
  import {
    emptyParsedInput,
    initWasm,
    parseLinks,
    parseMaxSizeInput,
    validateMaxSize
  } from './lib/wasm';
  import { iconAlert, iconBrandMark, iconDownload, iconSpinner } from './lib/icons';
  import type { AudioFormat, HealthInfo, JobRecord, QualityPreset } from './lib/types';

  let mode = $state<InterfaceMode>('basic');
  let showLegal = $state(false);
  let initialStoredMode = loadStoredAppearanceMode();
  let appearanceMode = $state<AppearanceMode>(initialStoredMode ?? getSystemAppearanceMode());
  let hasExplicitMode = $state(initialStoredMode !== null);
  let colorTheme = $state<ColorThemeId>(loadStoredColorTheme());
  let rawInput = $state('');
  let quality = $state<QualityPreset>('original');
  let maxSizeRaw = $state<string | number | null>('');
  let audioOnly = $state(false);
  let audioFormat = $state<AudioFormat>('m4a');
  let wasmReady = $state(false);
  let health = $state<HealthInfo | null>(null);

  let submitting = $state(false);
  let cancelling = $state(false);
  let formError = $state<string | null>(null);
  let maxSizeBadInput = $state(false);
  let fallbackPending = $state(false);
  let fallbackError = $state<string | null>(null);

  let activeJob = $state<JobRecord | null>(null);
  let activeToken = $state<string | null>(null);
  let progressContainer = $state<HTMLDivElement | null>(null);
  let progressViewRef: { focusHeading: () => void; focusAfterCancel: () => void } | null = null;
  let linkAreaRef: { focusInput: () => void } | null = null;
  let legalFooterLinkEl = $state<HTMLAnchorElement | null>(null);
  let formErrorEl = $state<HTMLDivElement | null>(null);
  let sseConnected = $state(true);
  let autoTriggeredFor = $state<string | null>(null);
  let nowMs = $state(Date.now());
  let disposed = false;

  const LEGAL_HASHES = new Set([
    '#privacy-legal',
    '#privacy-notice',
    '#cookies-storage',
    '#global-rights',
    '#about-project',
    '#open-source',
    '#accessibility'
  ]);

  let unsubSse: (() => void) | null = null;
  let unsubSystemTheme: (() => void) | null = null;
  let tickTimer: number | undefined;
  let heartbeatTimer: number | undefined;

  function syncLegalFromHash() {
    showLegal = LEGAL_HASHES.has(window.location.hash);
  }

  let parsed = $derived.by(() => {
    const _ready = wasmReady;
    void _ready;
    if (!rawInput.trim()) return emptyParsedInput();
    return parseLinks(rawInput);
  });

  $effect(() => {
    if (mode !== 'advanced') {
      maxSizeBadInput = false;
    }
    void mode;
    if (formError) formError = null;
  });

  $effect(() => {
    document.title = showLegal
      ? 'Privacy & Legal — TYDL'
      : 'TYDL — TikTok & YouTube Downloader';
  });

  let maxSizeValidation = $derived.by(() => {
    if (maxSizeBadInput) {
      return { ok: false, value: null as number | null, error: 'Enter a valid number (for example 5 or 9.5).' };
    }
    const mb = parseMaxSizeInput(maxSizeRaw);
    if (mb === null) return { ok: true, value: null as number | null, error: null as string | null };
    const check = validateMaxSize(mb);
    return { ok: check.ok, value: check.ok ? mb : null, error: check.error };
  });

  let isJobRunning = $derived(
    activeJob !== null &&
      (activeJob.stage === 'queued' ||
        activeJob.stage === 'resolving_urls' ||
        activeJob.stage === 'extracting_playlists' ||
        activeJob.stage === 'extracting_direct_url' ||
        activeJob.stage === 'downloading' ||
        activeJob.stage === 'remuxing' ||
        activeJob.stage === 'compressing' ||
        activeJob.stage === 'packaging_zip')
  );

  let effectiveMaxSizeOk = $derived(mode === 'basic' || audioOnly ? true : maxSizeValidation.ok);

  let canSubmit = $derived(
    !submitting && !isJobRunning && parsed.valid.length > 0 && effectiveMaxSizeOk
  );

  let downloadUrl = $derived(
    activeJob && activeToken
      ? activeJob.output_kind === 'direct'
        ? buildDirectDownloadUrl(activeJob.id, activeToken)
        : buildDownloadUrl(activeJob.id, activeToken)
      : ''
  );

  let remainingText = $derived.by(() => {
    if (!activeJob) return '';
    const diffMs = new Date(activeJob.expires_at).getTime() - nowMs;
    if (diffMs <= 0) return 'Expired';
    const totalSec = Math.floor(diffMs / 1000);
    const mins = Math.floor(totalSec / 60);
    const secs = totalSec % 60;
    return `${mins}m ${String(secs).padStart(2, '0')}s left`;
  });

  let hasAnyPlaylist = $derived(
    parsed.youtube_playlist_count > 0 ||
      parsed.valid.some((l) => l.kind === 'video' && Boolean(l.playlist_id))
  );

  let wantsZip = $derived(hasAnyPlaylist || parsed.valid.length > 1);

  let submitLabel = $derived.by(() => {
    if (submitting) return 'Starting…';
    if (isJobRunning) return 'Processing…';
    return 'Download Now';
  });

  onMount(async () => {
    syncLegalFromHash();
    window.addEventListener('hashchange', syncLegalFromHash);
    window.addEventListener('popstate', syncLegalFromHash);

    applyTheme(appearanceMode, colorTheme);
    unsubSystemTheme = subscribeSystemAppearance((sysMode) => {
      if (!hasExplicitMode) {
        appearanceMode = sysMode;
        applyTheme(appearanceMode, colorTheme);
      }
    });

    wasmReady = await initWasm();
    if (disposed) return;

    fetchHealth()
      .then((h) => {
        if (!disposed) health = h;
      })
      .catch(() => {
        if (!disposed) health = null;
      });

    tickTimer = window.setInterval(() => {
      nowMs = Date.now();
    }, 1000);

    const stored = loadActiveJob();
    if (stored) {
      try {
        const job = await fetchJob(stored.id, stored.token);
        if (!disposed) attachJob(job, stored.token, false);
      } catch {
        clearActiveJob();
      }
    }
  });

  onDestroy(() => {
    disposed = true;
    detachStreams();
    unsubSystemTheme?.();
    window.removeEventListener('hashchange', syncLegalFromHash);
    window.removeEventListener('popstate', syncLegalFromHash);
    if (tickTimer !== undefined) window.clearInterval(tickTimer);
  });

  let submitDisabledReason = $derived.by(() => {
    if (submitting) return 'Starting download job.';
    if (isJobRunning) return 'A download job is currently running. Wait for it to finish or cancel it.';
    if (!rawInput.trim()) return 'Paste at least one TikTok or YouTube URL to enable Download Now.';
    if (parsed.valid.length === 0) return 'Fix the invalid URLs before downloading.';
    if (mode === 'advanced' && !audioOnly && !maxSizeValidation.ok) return maxSizeValidation.error ?? 'Fix the maximum size setting.';
    return '';
  });

  async function openLegalView(event: MouseEvent) {
    event.preventDefault();
    showLegal = true;
    if (window.location.hash !== '#privacy-legal') {
      window.history.pushState(null, '', '#privacy-legal');
    }
    window.scrollTo({ top: 0, behavior: preferredScrollBehavior() });
  }

  async function closeLegalView(returnTo: 'footer' | 'top' = 'top') {
    showLegal = false;
    if (LEGAL_HASHES.has(window.location.hash)) {
      window.history.pushState(null, '', window.location.pathname + window.location.search);
    }
    await tick();
    if (returnTo === 'footer' && legalFooterLinkEl) {
      legalFooterLinkEl.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'nearest' });
      legalFooterLinkEl.focus({ preventScroll: true });
    } else {
      window.scrollTo({ top: 0, behavior: preferredScrollBehavior() });
      document.getElementById('main-content')?.focus({ preventScroll: true });
    }
  }

  function handleSelectAppearance(next: AppearanceMode) {
    hasExplicitMode = true;
    appearanceMode = next;
    saveAppearanceMode(next);
    applyTheme(appearanceMode, colorTheme);
  }

  function handleSelectColorTheme(next: ColorThemeId) {
    colorTheme = next;
    saveColorTheme(next);
    applyTheme(appearanceMode, colorTheme);
  }

  function detachStreams() {
    unsubSse?.();
    unsubSse = null;
    if (heartbeatTimer !== undefined) {
      window.clearInterval(heartbeatTimer);
      heartbeatTimer = undefined;
    }
  }

  function attachJob(job: JobRecord, token: string, allowAutoDownload: boolean) {
    detachStreams();
    activeJob = job;
    activeToken = token;
    saveActiveJob({ id: job.id, token });

    unsubSse = subscribeJobEvents(
      job.id,
      token,
      (updated) => {
        const prevStage = activeJob?.stage;
        activeJob = updated;
        if (
          allowAutoDownload &&
          updated.output_filename &&
          (updated.stage === 'ready' ||
            updated.stage === 'direct_ready' ||
            updated.stage === 'partial_failure') &&
          autoTriggeredFor !== updated.id
        ) {
          const url =
            updated.output_kind === 'direct'
              ? buildDirectDownloadUrl(updated.id, token)
              : buildDownloadUrl(updated.id, token);
          triggerBrowserDownload(updated.id, url, updated.output_filename);
          if (prevStage !== updated.stage) {
            progressContainer?.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'nearest' });
          }
        }
      },
      (connected) => {
        sseConnected = connected;
      }
    );

    heartbeatTimer = window.setInterval(async () => {
      if (!activeJob || !activeToken) return;
      if (
        activeJob.stage === 'delivering' ||
        activeJob.stage === 'ready' ||
        activeJob.stage === 'partial_failure'
      ) {
        const res = await sendHeartbeat(activeJob.id, activeToken);
        if (res && activeJob) {
          activeJob = { ...activeJob, expires_at: res.expires_at };
        }
      }
    }, 30000);
  }

  function triggerBrowserDownload(jobId: string, url: string, filename: string) {
    autoTriggeredFor = jobId;
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.rel = 'noopener';
    anchor.style.display = 'none';
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
  }

  async function handleFallbackToServer() {
    if (!activeJob || !activeToken || fallbackPending) return;
    fallbackPending = true;
    fallbackError = null;
    try {
      await requestServerFallback(activeJob.id, activeToken);
      autoTriggeredFor = null;
    } catch (err) {
      fallbackError =
        err instanceof Error ? err.message : 'Could not start server download fallback.';
    } finally {
      fallbackPending = false;
    }
  }

  async function handleSubmit(event: SubmitEvent) {
    event.preventDefault();
    if (submitting) return;
    formError = null;
    if (!canSubmit) {
      if (isJobRunning) {
        formError = 'A job is already in progress below. Cancel it before starting a new one.';
      } else if (!rawInput.trim()) {
        formError = 'Paste at least one TikTok or YouTube URL first.';
      } else if (parsed.valid.length === 0) {
        formError = 'Fix the invalid URLs highlighted above before downloading.';
      } else if (mode === 'advanced' && !audioOnly && !maxSizeValidation.ok) {
        formError = maxSizeValidation.error;
      }
      await tick();
      formErrorEl?.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'nearest' });
      return;
    }

    // Basic mode uses original quality and no size cap; single non-playlist video tries browser-direct first.
    const submitQuality: QualityPreset = mode === 'basic' ? 'original' : quality;
    const submitMaxSize: number | null =
      mode === 'basic' || audioOnly ? null : maxSizeValidation.value;
    const preferDirect =
      mode === 'basic' &&
      !audioOnly &&
      !wantsZip &&
      parsed.valid.length === 1 &&
      parsed.valid[0].kind === 'video' &&
      !parsed.valid[0].playlist_id;

    submitting = true;
    try {
      const result = await createJob(
        rawInput,
        submitQuality,
        submitMaxSize,
        true,
        audioOnly,
        audioFormat,
        preferDirect
      );
      autoTriggeredFor = null;
      attachJob(result.job, result.download_token, true);
      await tick();
      progressContainer?.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'start' });
      progressViewRef?.focusHeading();
    } catch (err) {
      formError = err instanceof Error ? err.message : 'Unable to start download job.';
    } finally {
      submitting = false;
    }
  }

  async function handleCancel() {
    if (!activeJob || !activeToken || cancelling) return;
    cancelling = true;
    try {
      await cancelJob(activeJob.id, activeToken);
      await tick();
      progressViewRef?.focusAfterCancel();
    } catch {
      formError = 'Could not send cancellation request.';
    } finally {
      cancelling = false;
    }
  }

  async function handleReset() {
    detachStreams();
    clearActiveJob();
    activeJob = null;
    activeToken = null;
    autoTriggeredFor = null;
    formError = null;
    fallbackError = null;
    fallbackPending = false;
    cancelling = false;
    await tick();
    linkAreaRef?.focusInput();
  }

  function handleManualDownload() {
    if (activeJob) autoTriggeredFor = activeJob.id;
  }
</script>

<div class="page-shell">
  <a href="#main-content" class="skip-link sr-only">Skip to main content</a>
  <header class="topbar">
    <a href="/" class="brand" aria-label="TYDL Home" onclick={(e) => { if (showLegal) { e.preventDefault(); void closeLegalView('top'); } }}>
      <span class="brand-mark" aria-hidden="true">{@html iconBrandMark}</span>
      <span class="brand-word">TYDL</span>
    </a>

    <div class="readiness">
      <div class="status-pills" role="status" aria-label="Server readiness">
        {#if health}
          <span
            class="status-pill mono"
            class:pill-ok={health.encoder.nvenc_available}
            class:pill-warn={!health.encoder.nvenc_available}
            title={health.encoder.nvenc_available
              ? 'NVIDIA NVENC hardware encoding ready'
              : 'Using CPU libx264 fallback'}
          >
            <span class="dot" aria-hidden="true"></span>
            <span class="sr-only">Encoder: </span>{health.encoder.nvenc_available ? 'NVENC' : 'CPU'}
            <span class="sr-only">
              {health.encoder.nvenc_available ? ' hardware encoding ready' : ' software fallback ready'}
            </span>
          </span>
          <span
            class="status-pill mono"
            class:pill-ok={health.downloader.ytdlp_available}
            class:pill-err={!health.downloader.ytdlp_available}
            title={health.downloader.ytdlp_available ? 'MP4 pipeline ready' : 'Downloader unavailable'}
          >
            <span class="dot" aria-hidden="true"></span>
            <span class="sr-only">Pipeline: </span>MP4
            <span class="sr-only">
              {health.downloader.ytdlp_available ? ' ready' : ' unavailable'}
            </span>
          </span>
        {:else}
          <span class="status-pill mono pill-muted">Checking…</span>
        {/if}
      </div>
      <ThemeSelector
        mode={appearanceMode}
        theme={colorTheme}
        onSelectMode={handleSelectAppearance}
        onSelectTheme={handleSelectColorTheme}
      />
    </div>
  </header>

  <main id="main-content" tabindex="-1" class="workspace" class:is-basic={mode === 'basic' && !showLegal}>
    {#if showLegal}
      <PrivacyLegalView
        retentionMinutes={health?.limits.retention_minutes ?? 60}
        onBack={() => void closeLegalView('footer')}
      />
    {:else}
    <ModeTabs bind:mode disabled={submitting} />

    {#if mode !== 'basic'}
      <div id="tydl-panel-basic" role="tabpanel" aria-labelledby="tydl-tab-basic" hidden></div>
    {/if}
    {#if mode !== 'advanced'}
      <div id="tydl-panel-advanced" role="tabpanel" aria-labelledby="tydl-tab-advanced" hidden></div>
    {/if}

    <div
      id={`tydl-panel-${mode}`}
      role="tabpanel"
      aria-labelledby={`tydl-tab-${mode}`}
      class="panel-wrap"
    >
      {#if mode === 'advanced'}
        <div class="intro">
          <h1>{audioOnly ? 'Download TikTok & YouTube audio' : 'Download TikTok & YouTube as MP4'}</h1>
          <p>
            {#if audioOnly}
              Paste videos or full YouTube playlists to extract audio without video (M4A, MP3, Opus, WAV, or FLAC).
            {:else}
              Paste videos or full YouTube playlists. Original picks the best compatible MP4 with no
              re-encoding; remuxing or transcoding runs only when needed or requested.
            {/if}
          </p>
        </div>
      {:else}
        <h1 class="sr-only">
          {audioOnly
            ? 'TYDL — Download TikTok and YouTube Audio'
            : 'TYDL — Download TikTok and YouTube Videos'}
        </h1>
      {/if}

      <form
        class="composer-sheet"
        class:basic-sheet={mode === 'basic'}
        onsubmit={handleSubmit}
        novalidate
      >
        <LinkArea
          bind:this={linkAreaRef}
          bind:value={rawInput}
          {parsed}
          disabled={submitting}
          minimal={mode === 'basic'}
          onPasteError={(msg) => (formError = msg)}
          onUserInput={() => {
            if (formError) formError = null;
          }}
        />

        {#if mode === 'advanced'}
          <div class="divider"></div>

          <OptionsBar
            bind:quality
            bind:maxSizeRaw
            bind:audioOnly
            bind:audioFormat
            maxSizeError={maxSizeValidation.error}
            disabled={submitting}
            onAudioOnlyChange={() => {
              if (formError) formError = null;
            }}
            onMaxSizeBadInput={(bad) => {
              maxSizeBadInput = bad;
            }}
            onMaxSizeEdit={() => {
              if (formError) formError = null;
            }}
          />
        {/if}

        {#if formError}
          <div bind:this={formErrorEl} class="form-error" role="alert">
            <span class="err-icon" aria-hidden="true">{@html iconAlert}</span>
            <span>{formError}</span>
          </div>
        {/if}

        {#if submitDisabledReason}
          <span id="tydl-submit-reason" class="sr-only">{submitDisabledReason}</span>
        {/if}

        {#if mode === 'basic'}
          <AudioOnlyToggle
            bind:checked={audioOnly}
            bind:audioFormat
            disabled={submitting}
            compact
            id="tydl-audio-only-basic"
            onChange={() => {
              if (formError) formError = null;
            }}
          />
          <div class="basic-submit-row">
            <button
              type="submit"
              class="btn-primary basic-submit-btn"
              aria-disabled={!canSubmit || undefined}
              aria-describedby={!canSubmit ? 'tydl-submit-reason' : undefined}
              aria-busy={submitting || isJobRunning}
            >
              {@html submitting || isJobRunning ? iconSpinner : iconDownload}
              <span>{submitLabel}</span>
            </button>
          </div>
        {:else}
          <div class="submit-row">
            <span class="submit-meta">
              {#if isJobRunning}
                Job in progress below · Click Cancel to stop
              {:else if wantsZip}
                {audioOnly
                  ? 'Multiple items or playlist will deliver one ZIP of audio files'
                  : 'Multiple videos or playlist will deliver one ZIP archive'}
              {:else if audioOnly}
                Single link delivers audio · Multiple links deliver one ZIP
              {:else}
                Single video delivers MP4 · Multiple videos deliver one ZIP
              {/if}
            </span>
            <button
              type="submit"
              class="btn-primary submit-btn"
              aria-disabled={!canSubmit || undefined}
              aria-describedby={!canSubmit ? 'tydl-submit-reason' : undefined}
              aria-busy={submitting || isJobRunning}
            >
              {@html submitting || isJobRunning ? iconSpinner : iconDownload}
              <span>{submitLabel}</span>
            </button>
          </div>
        {/if}
      </form>
    </div>

    {#if activeJob && activeToken}
      <div bind:this={progressContainer} class="progress-anchor">
        <ProgressView
          bind:this={progressViewRef}
          job={activeJob}
          {downloadUrl}
          {sseConnected}
          {remainingText}
          autoTriggered={autoTriggeredFor === activeJob.id}
          retentionMinutes={health?.limits.retention_minutes ?? 60}
          {cancelling}
          onCancel={handleCancel}
          onReset={handleReset}
          onManualDownload={handleManualDownload}
          onFallbackToServer={handleFallbackToServer}
          {fallbackPending}
          {fallbackError}
        />
      </div>
    {/if}
    {/if}
  </main>

  <footer class="footer">
    <div class="footer-top">
      <span>
        Files expire after {health?.limits.retention_minutes ?? 60} min and auto-extend while downloading.
      </span>
      <nav class="credits mono" aria-label="Powered by open-source technologies">
        <a
          href="https://github.com/yt-dlp/yt-dlp"
          target="_blank"
          rel="noopener noreferrer"
          aria-label="yt-dlp on GitHub (opens in a new tab)"
        >yt-dlp</a>
        <span class="credit-sep" aria-hidden="true">·</span>
        <a
          href="https://ffmpeg.org/"
          target="_blank"
          rel="noopener noreferrer"
          aria-label="FFmpeg official website (opens in a new tab)"
        >FFmpeg</a>
        <span class="credit-sep" aria-hidden="true">·</span>
        <a
          href="https://www.rust-lang.org/"
          target="_blank"
          rel="noopener noreferrer"
          aria-label="Rust official website (opens in a new tab)"
        >Rust</a>
        <span class="credit-sep" aria-hidden="true">/</span>
        <a
          href="https://webassembly.org/"
          target="_blank"
          rel="noopener noreferrer"
          aria-label="WebAssembly official website (opens in a new tab)"
        >WebAssembly</a>
      </nav>
    </div>
    <p class="footer-thanks">
      Made possible by amazing open-source projects and the communities behind them. <span role="img" aria-label="heart">❤️</span>
      <span class="credit-sep" aria-hidden="true">·</span>
      <a
        bind:this={legalFooterLinkEl}
        href="#privacy-legal"
        class="legal-link"
        aria-current={showLegal ? 'page' : undefined}
        onclick={openLegalView}
      >Privacy &amp; Legal</a>
    </p>
  </footer>
</div>

<style>
  .page-shell {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
    max-width: 820px;
    margin: 0 auto;
    padding: 1.25rem clamp(1rem, 4vw, 2rem) 2.5rem;
  }

  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1rem;
    flex-wrap: wrap;
    padding-bottom: 1.5rem;
  }

  .brand {
    display: inline-flex;
    align-items: center;
    gap: 0.55rem;
    text-decoration: none;
    color: var(--color-ink);
  }

  .brand-mark {
    display: inline-flex;
    color: var(--color-primary);
    border-radius: 6px;
    border: 1px solid var(--color-primary-border);
  }

  .brand-word {
    font-family: var(--font-display);
    font-size: 1.125rem;
    font-weight: 700;
    letter-spacing: -0.025em;
  }

  .readiness {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    flex-wrap: wrap;
  }

  .status-pills {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    flex-wrap: wrap;
  }

  .status-pill {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    padding: 0.24rem 0.6rem;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-chip);
    background: var(--color-surface);
    font-size: 0.72rem;
    font-weight: 500;
    color: var(--color-ink-muted);
  }

  .status-pill .dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--color-border-strong);
  }

  .pill-ok {
    border-color: var(--color-ok-border);
    background: var(--color-ok-soft);
    color: var(--color-ok);
  }

  .pill-ok .dot {
    background: var(--color-ok);
  }

  .pill-warn {
    border-color: var(--color-warn-border);
    background: var(--color-warn-soft);
    color: var(--color-warn);
  }

  .pill-warn .dot {
    background: var(--color-warn);
  }

  .pill-err {
    border-color: var(--color-error-border);
    background: var(--color-error-soft);
    color: var(--color-error);
  }

  .pill-err .dot {
    background: var(--color-error);
  }

  .pill-muted {
    color: var(--color-ink-subtle);
  }

  .workspace {
    display: flex;
    flex-direction: column;
    gap: 1.5rem;
    flex: 1;
  }

  .workspace.is-basic {
    padding-top: clamp(1rem, 6vh, 3.5rem);
  }

  .panel-wrap {
    display: flex;
    flex-direction: column;
    gap: 1.35rem;
  }

  .intro {
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: clamp(1.625rem, 3.2vw, 2.125rem);
    font-weight: 700;
    letter-spacing: -0.025em;
    line-height: 1.12;
    color: var(--color-ink);
    text-wrap: balance;
  }

  .intro p {
    margin: 0;
    max-width: 64ch;
    min-height: calc(3 * 1.55em);
    font-size: 0.96875rem;
    line-height: 1.55;
    color: var(--color-ink-muted);
    text-wrap: pretty;
  }

  .composer-sheet {
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sheet);
    background: var(--color-surface);
    box-shadow: var(--shadow-sheet);
    padding: clamp(1.1rem, 2.8vw, 1.5rem);
    display: flex;
    flex-direction: column;
    gap: 1.25rem;
  }

  .basic-sheet {
    padding: clamp(1.1rem, 2.8vw, 1.65rem);
    gap: 1.35rem;
  }

  .divider {
    height: 1px;
    background: var(--color-divider);
  }

  .form-error {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.65rem 0.85rem;
    border: 1px solid var(--color-danger-border);
    border-radius: var(--radius-control);
    background: var(--color-danger-soft);
    color: var(--color-danger);
    font-size: 0.8125rem;
  }

  .err-icon {
    display: inline-flex;
    flex-shrink: 0;
  }

  .basic-submit-row {
    display: flex;
    justify-content: center;
  }

  .basic-submit-btn {
    min-width: 240px;
    min-height: 50px;
    padding: 0 2rem;
    font-size: 1rem;
  }

  .submit-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding-top: 0.25rem;
    flex-wrap: wrap;
  }

  .submit-meta {
    font-size: 0.78125rem;
    color: var(--color-ink-subtle);
  }

  .submit-btn {
    min-width: 210px;
  }

  .progress-anchor {
    scroll-margin-top: 1rem;
  }

  .footer {
    margin-top: 2.5rem;
    padding-top: 1rem;
    border-top: 1px solid var(--color-border);
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
    font-size: 0.76rem;
    color: var(--color-text-subtle);
  }

  .footer-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem 1rem;
    flex-wrap: wrap;
  }

  .credits {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem 0.35rem;
    flex-wrap: wrap;
  }

  .credits a {
    padding: 0.25rem 0.1rem;
    color: var(--color-text-secondary);
    text-decoration: underline;
    text-decoration-color: currentColor;
    text-underline-offset: 3px;
    border-radius: 3px;
    transition: color 150ms var(--ease-out-expo), text-decoration-color 150ms var(--ease-out-expo);
  }

  .credits a:hover {
    color: var(--color-accent-text);
    text-decoration-color: var(--color-accent-text);
  }

  .credits a:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
    color: var(--color-accent-text);
  }

  .credit-sep {
    color: var(--color-text-subtle);
  }

  .footer-thanks {
    margin: 0;
    font-size: 0.74rem;
    color: var(--color-text-subtle);
    display: flex;
    align-items: center;
    gap: 0.35rem;
    flex-wrap: wrap;
  }

  .legal-link {
    padding: 0.25rem 0.1rem;
    color: var(--color-text-secondary);
    text-decoration: underline;
    text-decoration-color: currentColor;
    text-underline-offset: 3px;
    border-radius: 3px;
    transition: color 150ms var(--ease-out-expo), text-decoration-color 150ms var(--ease-out-expo);
  }

  .legal-link:hover {
    color: var(--color-accent-text);
    text-decoration-color: var(--color-accent-text);
  }

  .legal-link:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
    color: var(--color-accent-text);
  }

  @media (pointer: coarse) {
    .credits a,
    .legal-link {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
      padding: 0 0.25rem;
    }
  }

  @media (max-width: 640px) {
    .workspace.is-basic {
      padding-top: 0.5rem;
    }
    .basic-submit-btn {
      width: 100%;
      min-width: 0;
    }
    .submit-row {
      flex-direction: column-reverse;
      align-items: stretch;
    }
    .submit-meta {
      text-align: center;
    }
    .submit-btn {
      width: 100%;
      min-width: 0;
    }
  }
</style>
