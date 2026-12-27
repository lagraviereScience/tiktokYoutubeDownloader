<script lang="ts">
  import type { AudioStrategy, EncoderKind, EncoderMode, JobRecord, JobStage } from './types';
  import { formatBytes } from './wasm';
  import {
    iconAlert,
    iconArchive,
    iconCheck,
    iconClear,
    iconDownload,
    iconTiktok,
    iconYoutube
  } from './icons';

  interface Props {
    job: JobRecord;
    downloadUrl: string;
    sseConnected: boolean;
    remainingText: string;
    autoTriggered: boolean;
    retentionMinutes?: number;
    cancelling?: boolean;
    onCancel: () => void;
    onReset: () => void;
    onManualDownload: () => void;
    onFallbackToServer?: () => void;
    fallbackPending?: boolean;
    fallbackError?: string | null;
  }

  let {
    job,
    downloadUrl,
    sseConnected,
    remainingText,
    autoTriggered,
    retentionMinutes = 60,
    cancelling = false,
    onCancel,
    onReset,
    onManualDownload,
    onFallbackToServer,
    fallbackPending = false,
    fallbackError = null
  }: Props = $props();

  let stageHeadingEl = $state<HTMLHeadingElement | null>(null);
  let newDownloadBtnEl = $state<HTMLButtonElement | null>(null);

  export function focusHeading() {
    stageHeadingEl?.focus();
  }

  export function focusAfterCancel() {
    if (newDownloadBtnEl) {
      newDownloadBtnEl.focus();
    } else {
      pendingCancelFocus = true;
      stageHeadingEl?.focus();
    }
  }

  const isOriginalJob = $derived(
    !job.audio_only && job.quality === 'original' && job.max_size_mb === null
  );

  const STAGE_STEPS: { key: JobStage[]; label: string }[] = $derived([
    { key: ['resolving_urls'], label: 'Resolve' },
    { key: ['extracting_playlists', 'extracting_direct_url'], label: 'Inspect' },
    { key: ['downloading'], label: 'Download' },
    {
      key: ['remuxing', 'compressing'],
      label:
        job.stage === 'compressing'
          ? job.audio_only
            ? 'Extract'
            : 'Transcode'
          : isOriginalJob
            ? 'Remux'
            : 'Process'
    },
    { key: ['packaging_zip'], label: 'Package' },
    { key: ['ready', 'direct_ready', 'partial_failure'], label: 'Ready' },
    { key: ['delivering', 'completed'], label: 'Deliver' }
  ]);

  const STAGE_LABEL: Record<JobStage, string> = $derived({
    queued: 'Queued for processing',
    resolving_urls: 'Resolving source',
    extracting_playlists: 'Extracting playlist entries',
    extracting_direct_url: 'Extracting direct media URL',
    direct_ready: 'Direct download ready (from source)',
    downloading: isOriginalJob
      ? 'Downloading original media'
      : 'Downloading source media',
    remuxing: 'Remuxing to MP4 (no re-encoding)',
    compressing: job.audio_only
      ? 'Extracting and converting audio'
      : 'Transcoding video to MP4',
    packaging_zip: job.audio_only ? 'Preparing audio ZIP archive' : 'Preparing ZIP archive',
    ready: 'Ready to download',
    delivering: 'Delivering files to your browser',
    completed: 'Download complete',
    partial_failure: 'Ready (some items failed)',
    failed: 'Job failed',
    cancelled: 'Job cancelled'
  });

  function audioStrategyLabel(strategy: AudioStrategy, kbps: number | null): string {
    switch (strategy) {
      case 'copy':
        return 'Audio copy';
      case 'transcode_aac':
        return kbps !== null ? `AAC ${kbps}k` : 'AAC';
      case 'transcode_mp3':
        return kbps !== null ? `MP3 ${kbps}k` : 'MP3';
      case 'transcode_opus':
        return kbps !== null ? `Opus ${kbps}k` : 'Opus';
      case 'transcode_wav':
        return 'WAV PCM';
      case 'transcode_flac':
        return 'FLAC';
    }
  }

  function fileExtUpper(name: string | null): string {
    if (!name) return '';
    const dot = name.lastIndexOf('.');
    if (dot <= 0 || dot === name.length - 1) return '';
    return name.slice(dot + 1).toUpperCase();
  }

  let isActive = $derived(
    job.stage === 'queued' ||
      job.stage === 'resolving_urls' ||
      job.stage === 'extracting_playlists' ||
      job.stage === 'extracting_direct_url' ||
      job.stage === 'downloading' ||
      job.stage === 'remuxing' ||
      job.stage === 'compressing' ||
      job.stage === 'packaging_zip'
  );

  let isDownloadable = $derived(
    Boolean(job.output_filename) &&
      (job.stage === 'ready' ||
        job.stage === 'direct_ready' ||
        job.stage === 'partial_failure' ||
        job.stage === 'delivering' ||
        job.stage === 'completed')
  );

  let isIndeterminate = $derived(
    isActive &&
      (job.overall_progress === null ||
        job.stage === 'resolving_urls' ||
        job.stage === 'extracting_playlists' ||
        job.stage === 'extracting_direct_url' ||
        job.stage === 'remuxing' ||
        job.stage === 'packaging_zip' ||
        job.stage === 'queued')
  );

  let currentStepIndex = $derived.by(() => {
    const idx = STAGE_STEPS.findIndex((s) => s.key.includes(job.stage));
    if (idx >= 0) return idx;
    if (job.stage === 'queued') return -1;
    return -1;
  });

  let isExpired = $derived(remainingText === 'Expired');

  let prevJobId: string | null = null;
  let prevStage: JobStage | null = null;
  let prevFailed = 0;
  let prevSse = true;
  let prevWarningCount = 0;
  let prevAutoTriggered = false;
  let prevExpired = false;
  let prevMilestone = -1;
  let prevError: string | null = null;
  let pendingCancelFocus = false;

  // Milestone live-region announcer (avoids spamming every single item update on large playlists).
  let liveAnnouncement = $state('');

  $effect(() => {
    const currentJobId = job.id;
    if (prevJobId !== currentJobId) {
      prevJobId = currentJobId;
      prevStage = null;
      prevFailed = 0;
      prevSse = sseConnected;
      prevWarningCount = 0;
      prevAutoTriggered = false;
      prevExpired = false;
      prevMilestone = -1;
      prevError = null;
      pendingCancelFocus = false;
      liveAnnouncement = '';
    }

    const msgs: string[] = [];
    const stageChanged = prevStage !== job.stage;
    if (stageChanged) {
      let msg = STAGE_LABEL[job.stage];
      if (job.total_items > 0) {
        if (
          job.stage === 'ready' ||
          job.stage === 'direct_ready' ||
          job.stage === 'completed' ||
          job.stage === 'partial_failure'
        ) {
          msg += ` — ${job.completed_items} of ${job.total_items} ready`;
          if (job.failed_items > 0) msg += `, ${job.failed_items} failed`;
        } else {
          msg += ` — ${job.total_items} item${job.total_items === 1 ? '' : 's'}`;
        }
      }
      if (job.stage === 'failed' && job.error) {
        msg += `: ${job.error}`;
        prevError = job.error;
      }
      msgs.push(msg);
      prevStage = job.stage;
      prevMilestone = -1;

      if (pendingCancelFocus && !isActive) {
        pendingCancelFocus = false;
        queueMicrotask(() => {
          if (newDownloadBtnEl) newDownloadBtnEl.focus();
          else stageHeadingEl?.focus();
        });
      }
    } else if (job.total_items >= 4 && isActive) {
      const ratio = job.completed_items / job.total_items;
      const bucket = Math.floor(ratio * 4);
      if (bucket > prevMilestone && bucket > 0 && bucket < 4) {
        msgs.push(`${job.completed_items} of ${job.total_items} ready`);
        prevMilestone = bucket;
      }
    }

    if (job.error && job.error !== prevError && !stageChanged) {
      msgs.push(job.error);
      prevError = job.error;
    }

    if (job.failed_items > prevFailed && !stageChanged) {
      msgs.push(`${job.failed_items} item${job.failed_items === 1 ? '' : 's'} failed`);
    }
    prevFailed = job.failed_items;

    if (sseConnected !== prevSse) {
      msgs.push(sseConnected ? 'Progress connection restored.' : 'Connection lost. Reconnecting…');
      prevSse = sseConnected;
    }

    if (job.warnings.length > prevWarningCount) {
      const added = job.warnings.slice(prevWarningCount);
      msgs.push(...added);
    }
    prevWarningCount = job.warnings.length;

    if (autoTriggered && !prevAutoTriggered && job.output_filename) {
      msgs.push(`Download started automatically: ${job.output_filename}`);
      prevAutoTriggered = true;
    } else if (!autoTriggered) {
      prevAutoTriggered = false;
    }

    if (isExpired && !prevExpired && job.output_kind === 'direct') {
      msgs.push('Direct download link expired.');
    }
    prevExpired = isExpired;

    if (msgs.length > 0) {
      liveAnnouncement = msgs.join('. ');
    }
  });

  function encoderLabel(mode: EncoderMode): string {
    if (job.audio_only) {
      const fmtLabel = job.audio_format.toUpperCase();
      switch (mode) {
        case 'stream_copy':
          return `Audio copy (${fmtLabel})`;
        case 'stream_copy+cpu':
          return `Audio copy + CPU ${fmtLabel}`;
        case 'cpu':
          return `CPU audio encode (${fmtLabel})`;
        default:
          return `Mixed audio (${fmtLabel})`;
      }
    }
    switch (mode) {
      case 'browser_direct':
        return 'Direct from source (0 server bandwidth)';
      case 'direct':
        return 'Direct download (no FFmpeg)';
      case 'direct+remux':
        return 'Direct + remux (no re-encode)';
      case 'mixed':
        return 'Mixed (direct / remux / encode)';
      case 'nvenc':
        return 'NVENC GPU';
      case 'nvenc+cpu':
        return 'NVENC GPU + CPU libx264';
      case 'cpu_fallback':
        return 'CPU libx264 (GPU fallback)';
      case 'cpu':
        return 'CPU libx264';
      case 'stream_copy':
        return 'Remuxed (no re-encode)';
      case 'stream_copy+cpu':
        return 'Remux + CPU';
    }
  }

  function itemEncoderShort(enc: EncoderKind): string {
    switch (enc) {
      case 'direct':
        return 'Direct';
      case 'nvenc':
        return 'NVENC';
      case 'cpu_fallback':
        return 'CPU fallback';
      case 'cpu':
        return 'libx264';
      case 'stream_copy':
        return 'Remux';
    }
  }
</script>

<section class="job-sheet" aria-label="Download progress and results">
  <span class="sr-only" role="status" aria-live="polite" aria-atomic="true">
    {liveAnnouncement}
  </span>
  <div class="job-header">
    <div class="job-title-group">
      <div class="stage-heading-row">
        <span
          class="status-dot"
          aria-hidden="true"
          class:is-active={isActive}
          class:is-ok={job.stage === 'ready' || job.stage === 'direct_ready' || job.stage === 'delivering' || job.stage === 'completed'}
          class:is-warn={job.stage === 'partial_failure'}
          class:is-danger={job.stage === 'failed' || job.stage === 'cancelled'}
        ></span>
        <h2 bind:this={stageHeadingEl} tabindex="-1" class="stage-title">{STAGE_LABEL[job.stage]}</h2>
        {#if !sseConnected && isActive}
          <span class="reconnect-chip">Reconnecting…</span>
        {/if}
      </div>
      {#if job.current_title}
        <p class="current-title">{job.current_title}</p>
      {/if}
    </div>

    <div class="header-actions">
      {#if isActive}
        <button
          type="button"
          class="btn-danger-outline"
          disabled={cancelling}
          aria-busy={cancelling}
          onclick={onCancel}
        >
          {@html iconClear}
          <span>{cancelling ? 'Cancelling…' : 'Cancel'}</span>
        </button>
      {:else}
        <button bind:this={newDownloadBtnEl} type="button" class="btn-ghost" onclick={onReset}>
          New download
        </button>
      {/if}
    </div>
  </div>

  <!-- 7-stage horizontal progress stepper -->
  <ol class="stepper" aria-label="Processing stages">
    {#each STAGE_STEPS as step, i}
      <li
        class="step-item"
        class:is-done={currentStepIndex > i}
        class:is-current={currentStepIndex === i}
        aria-current={currentStepIndex === i ? 'step' : undefined}
      >
        <span class="step-marker" aria-hidden="true"></span>
        <span class="step-label">
          {step.label}<span class="sr-only">
            {job.stage === 'failed' || job.stage === 'cancelled'
              ? ''
              : currentStepIndex > i
                ? ' (completed)'
                : currentStepIndex === i
                  ? ' (current step)'
                  : ' (upcoming)'}
          </span>
        </span>
      </li>
    {/each}
  </ol>

  <!-- Overall progress bar -->
  <div class="overall-block">
    <div
      class="progress-track"
      role="progressbar"
      aria-label={`Overall progress: ${STAGE_LABEL[job.stage]}`}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={!isIndeterminate && job.overall_progress !== null
        ? Math.min(100, Math.max(0, Math.round(job.overall_progress)))
        : undefined}
      aria-valuetext={job.stage === 'failed' || job.stage === 'cancelled'
        ? STAGE_LABEL[job.stage]
        : isIndeterminate
          ? `${STAGE_LABEL[job.stage]}, in progress`
          : `${Math.min(100, Math.max(0, Math.round(job.overall_progress ?? 0)))}% — ${STAGE_LABEL[job.stage]}`}
    >
      <div
        class="progress-fill"
        class:is-indeterminate={isIndeterminate}
        class:is-ok={job.stage === 'ready' || job.stage === 'direct_ready' || job.stage === 'delivering' || job.stage === 'completed'}
        class:is-warn={job.stage === 'partial_failure'}
        class:is-danger={job.stage === 'failed' || job.stage === 'cancelled'}
        style={`width: ${isIndeterminate ? 100 : Math.min(100, Math.max(0, Math.round(job.overall_progress ?? 0)))}%`}
      ></div>
    </div>

    <div class="metrics-row mono">
      <span>
        {#if job.total_items > 0}
          {job.completed_items}/{job.total_items} ready
          {#if job.failed_items > 0} · {job.failed_items} failed{/if}
          {#if job.active_items > 0} · {job.active_items} active{/if}
        {:else}
          Scanning links…
        {/if}
      </span>
      <span class="metrics-right">
        {#if job.encoder_mode}
          <span class="enc-tag" class:enc-warn={job.encoder_mode === 'cpu_fallback'}>
            {encoderLabel(job.encoder_mode)}
          </span>
        {/if}
        {#if !isIndeterminate && job.overall_progress !== null}
          <span>{Math.round(job.overall_progress)}%</span>
        {/if}
      </span>
    </div>
  </div>

  {#if job.error}
    <div class="notice notice-danger" role="alert">
      <span class="notice-icon">{@html iconAlert}</span>
      <span>{job.error}</span>
    </div>
  {/if}

  {#if job.warnings.length > 0}
    <div class="notice notice-warn">
      <span class="notice-icon">{@html iconAlert}</span>
      <ul>
        {#each job.warnings as w}
          <li>{w}</li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if isDownloadable}
    <div class="download-bar">
      <div class="download-meta">
        <span class="dl-icon" class:is-zip={job.output_kind === 'zip'} aria-hidden="true">
          {@html job.output_kind === 'zip' ? iconArchive : iconCheck}
        </span>
        <div>
          <p class="dl-filename mono">{job.output_filename}</p>
          <p class="dl-sub">
            {#if job.output_kind === 'direct'}
              Direct browser download from source MP4
            {:else if job.output_kind === 'zip'}
              {job.audio_only
                ? 'ZIP archive of individual audio files'
                : 'ZIP archive of individual MP4 files'}
            {:else if job.audio_only}
              Verified {fileExtUpper(job.output_filename) || 'audio'} file
            {:else}
              Verified MP4 video
            {/if}
            {#if job.output_size_bytes !== null} · <span class="mono">{formatBytes(job.output_size_bytes)}</span>{/if}
            {#if autoTriggered} · Download started automatically{/if}
          </p>
        </div>
      </div>

      <div class="dl-actions">
        {#if job.output_kind === 'direct' && isExpired}
          <span class="badge badge-muted">Direct link expired</span>
        {:else}
          <a
            href={downloadUrl}
            class="btn-primary dl-btn"
            download={job.output_filename ?? undefined}
            target={job.output_kind === 'direct' ? '_blank' : undefined}
            rel={job.output_kind === 'direct' ? 'noopener noreferrer' : 'noopener'}
            onclick={onManualDownload}
          >
            {@html iconDownload}
            <span>
              {#if job.output_kind === 'zip'}
                Download ZIP
              {:else if job.audio_only}
                Download {fileExtUpper(job.output_filename) || 'Audio'}
              {:else}
                Download MP4
              {/if}
              {#if job.output_filename}
                <span class="sr-only"> ({job.output_filename})</span>
              {/if}
              {#if job.output_kind === 'direct'}
                <span class="sr-only"> (opens in a new tab)</span>
              {/if}
            </span>
          </a>
        {/if}
        {#if job.output_kind === 'direct' && onFallbackToServer && !isExpired}
          <button
            type="button"
            class="btn-ghost"
            disabled={fallbackPending}
            onclick={onFallbackToServer}
          >
            {fallbackPending ? 'Switching…' : 'Download via server instead'}
          </button>
        {/if}
      </div>
    </div>

    {#if fallbackError}
      <div class="notice notice-danger fallback-notice" role="alert">
        <span class="notice-icon">{@html iconAlert}</span>
        <span>{fallbackError}</span>
      </div>
    {/if}

    <div class="retention-bar mono">
      {#if job.output_kind === 'direct'}
        <span>Direct link expires: {remainingText}</span>
        <span>Not stored on TYDL server</span>
      {:else}
        <span>Retention: {remainingText}</span>
        <span>Auto-extends by {retentionMinutes} min while downloading</span>
      {/if}
    </div>
  {/if}

  {#if job.items.length > 0}
    <div class="items-wrap">
      <div class="items-head" aria-hidden="true">
        <span>{job.audio_only ? 'Audio' : 'Video'}</span>
        <span>Status &amp; Output</span>
      </div>
      <ul class="items-list">
        {#each job.items as item (item.id)}
          <li class="item-row" class:is-failed={item.status === 'failed'}>
            <div class="item-main">
              <span class="platform-icon" aria-hidden="true">
                {@html item.platform === 'youtube' ? iconYoutube : iconTiktok}
              </span>
              <div class="item-text">
                <p class="item-title">
                  <span class="sr-only">{item.platform === 'youtube' ? 'YouTube: ' : 'TikTok: '}</span>{item.title}
                </p>
                {#if item.status === 'downloading' || item.status === 'verifying' || item.status === 'remuxing' || item.status === 'compressing'}
                  {@const pct = item.status === 'downloading' ? item.download_progress : item.status === 'verifying' ? null : item.compress_progress}
                  {@const itemIndeterminate = item.status === 'verifying' || (item.status === 'remuxing' && (pct === null || pct <= 0)) || pct === null}
                  {@const itemStageWord = item.status === 'downloading' ? 'Downloading' : item.status === 'verifying' ? 'Verifying' : item.status === 'remuxing' ? 'Remuxing' : job.audio_only ? 'Extracting audio' : 'Encoding'}
                  <div class="item-progress">
                    <div
                      class="progress-track thin"
                      role="progressbar"
                      aria-label={`${item.title}: ${itemStageWord}`}
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={!itemIndeterminate && pct !== null ? Math.round(pct) : undefined}
                      aria-valuetext={itemIndeterminate ? `${itemStageWord}, in progress` : `${Math.round(pct ?? 0)}% — ${itemStageWord}`}
                    >
                      <div
                        class="progress-fill"
                        class:is-indeterminate={itemIndeterminate}
                        style={`width: ${itemIndeterminate ? 100 : Math.min(100, Math.max(0, Math.round(pct ?? 0)))}%`}
                      ></div>
                    </div>
                    <span class="item-pct mono">
                      <span aria-hidden="true">
                        {item.status === 'downloading'
                          ? 'DL'
                          : item.status === 'verifying'
                            ? 'CHK'
                            : item.status === 'remuxing'
                              ? 'RMX'
                              : job.audio_only
                                ? 'AUD'
                                : 'ENC'}
                      </span>
                      <span class="sr-only">{itemStageWord}</span>
                      {!itemIndeterminate && pct !== null ? ` ${Math.round(pct)}%` : ''}
                    </span>
                  </div>
                {/if}
                {#if item.warning}
                  <p class="item-warn">{item.warning}</p>
                {/if}
                {#if item.error}
                  <p class="item-error">{item.error}</p>
                {/if}
              </div>
            </div>

            <div class="item-right mono">
              {#if item.status === 'ready'}
                <span class="badge badge-ok">{formatBytes(item.output_size_bytes)}</span>
                {#if job.audio_only && fileExtUpper(item.output_filename)}
                  <span class="meta-pill">{fileExtUpper(item.output_filename)}</span>
                {/if}
                {#if item.encoder_used && !job.audio_only}
                  <span class="meta-pill" class:pill-warn-item={item.encoder_used === 'cpu_fallback'}>
                    {itemEncoderShort(item.encoder_used)}
                  </span>
                {/if}
                {#if item.audio_strategy}
                  <span class="meta-pill">
                    {audioStrategyLabel(item.audio_strategy, item.audio_bitrate_kbps)}
                  </span>
                {/if}
              {:else if item.status === 'failed'}
                <span class="badge badge-danger">Failed</span>
              {:else if item.status === 'cancelled'}
                <span class="badge badge-muted">Cancelled</span>
              {:else if item.status === 'downloading'}
                <span class="badge badge-accent">Downloading</span>
              {:else if item.status === 'verifying'}
                <span class="badge badge-accent">Verifying</span>
              {:else if item.status === 'remuxing'}
                <span class="badge badge-accent">Remuxing</span>
              {:else if item.status === 'compressing'}
                <span class="badge badge-accent">{job.audio_only ? 'Extracting' : 'Transcoding'}</span>
              {:else}
                <span class="badge badge-muted">Pending</span>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    </div>
  {/if}
</section>

<style>
  .job-sheet {
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sheet);
    background: var(--color-surface);
    box-shadow: var(--shadow-sheet);
    overflow: hidden;
    animation: sheet-enter 280ms var(--ease-out-expo);
  }

  @keyframes sheet-enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  .job-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1rem;
    padding: 1.25rem 1.375rem 0.95rem;
  }

  .job-title-group {
    min-width: 0;
  }

  .stage-heading-row {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    flex-wrap: wrap;
  }

  .status-dot {
    width: 9px;
    height: 9px;
    border-radius: 999px;
    background: var(--color-border-strong);
    flex-shrink: 0;
  }

  .status-dot.is-active {
    background: var(--color-accent-strong);
  }

  .status-dot.is-ok {
    background: var(--color-ok);
  }

  .status-dot.is-warn {
    background: var(--color-warn);
  }

  .status-dot.is-danger {
    background: var(--color-danger);
  }

  .stage-title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 1.0625rem;
    font-weight: 700;
    letter-spacing: -0.015em;
    color: var(--color-ink);
  }

  .reconnect-chip {
    font-size: 0.72rem;
    color: var(--color-warn);
    background: var(--color-warn-soft);
    border: 1px solid var(--color-warn-border);
    padding: 0.1rem 0.45rem;
    border-radius: var(--radius-chip);
  }

  .current-title {
    margin: 0.3rem 0 0;
    font-size: 0.84375rem;
    color: var(--color-ink-muted);
    overflow-wrap: anywhere;
  }

  .header-actions {
    flex-shrink: 0;
  }

  .stepper {
    list-style: none;
    margin: 0;
    padding: 0 1.375rem 0.9rem;
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 0.35rem;
  }

  .step-item {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    align-items: flex-start;
  }

  .step-marker {
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: var(--color-progress-track);
  }

  .step-item.is-done .step-marker {
    background: var(--color-ok);
  }

  .step-item.is-current .step-marker {
    background: var(--color-accent-strong);
  }

  .step-label {
    font-size: 0.7rem;
    color: var(--color-ink-subtle);
    font-weight: 500;
  }

  .step-item.is-done .step-label {
    color: var(--color-ok);
  }

  .step-item.is-current .step-label {
    color: var(--color-accent-text);
    font-weight: 600;
  }

  .overall-block {
    padding: 0 1.375rem 1.15rem;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .metrics-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    font-size: 0.76rem;
    color: var(--color-ink-muted);
    flex-wrap: wrap;
  }

  .metrics-right {
    display: flex;
    align-items: center;
    gap: 0.65rem;
  }

  .enc-tag {
    color: var(--color-ok);
    background: var(--color-ok-soft);
    border: 1px solid var(--color-ok-border);
    padding: 0.1rem 0.45rem;
    border-radius: var(--radius-chip);
    font-size: 0.71rem;
  }

  .enc-tag.enc-warn {
    color: var(--color-warn);
    background: var(--color-warn-soft);
    border-color: var(--color-warn-border);
  }

  .notice {
    margin: 0 1.375rem 1rem;
    padding: 0.7rem 0.85rem;
    border-radius: var(--radius-control);
    display: flex;
    align-items: flex-start;
    gap: 0.55rem;
    font-size: 0.8125rem;
    line-height: 1.45;
  }

  .notice-icon {
    display: inline-flex;
    margin-top: 2px;
    flex-shrink: 0;
  }

  .notice ul {
    margin: 0;
    padding-left: 1rem;
  }

  .notice-danger {
    background: var(--color-danger-soft);
    border: 1px solid var(--color-danger-border);
    color: var(--color-danger);
  }

  .notice-warn {
    background: var(--color-warning-soft);
    border: 1px solid var(--color-warning-border);
    color: var(--color-warning-text);
  }

  .download-bar {
    margin: 0 1.375rem;
    padding: 1rem 1.1rem;
    border: 1px solid var(--color-ok-border);
    border-radius: var(--radius-control);
    background: var(--color-ok-soft);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    flex-wrap: wrap;
  }

  .download-meta {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    min-width: 0;
  }

  .dl-icon {
    width: 34px;
    height: 34px;
    border-radius: var(--radius-chip);
    background: var(--color-success);
    color: var(--color-success-contrast);
    display: grid;
    place-items: center;
    flex-shrink: 0;
  }

  .dl-icon.is-zip {
    background: var(--color-primary);
    border: 1px solid var(--color-primary-border);
    color: var(--color-primary-contrast);
  }

  .dl-filename {
    margin: 0;
    font-size: 0.84375rem;
    font-weight: 600;
    color: var(--color-ink);
    word-break: break-word;
  }

  .dl-sub {
    margin: 0.15rem 0 0;
    font-size: 0.76rem;
    color: var(--color-success-text);
  }

  .dl-actions {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    flex-wrap: wrap;
  }

  .fallback-notice {
    margin-top: 0.75rem;
  }

  .dl-btn {
    text-decoration: none;
    white-space: nowrap;
  }

  .retention-bar {
    margin: 0.65rem 1.375rem 1.15rem;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    font-size: 0.72rem;
    color: var(--color-ink-subtle);
    flex-wrap: wrap;
  }

  .items-wrap {
    border-top: 1px solid var(--color-border);
  }

  .items-head {
    display: flex;
    justify-content: space-between;
    padding: 0.55rem 1.375rem;
    background: var(--color-surface-subtle);
    border-bottom: 1px solid var(--color-border);
    font-size: 0.72rem;
    font-weight: 600;
    color: var(--color-ink-subtle);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .items-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .item-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1rem;
    padding: 0.85rem 1.375rem;
    border-bottom: 1px solid var(--color-divider);
  }

  .item-row:last-child {
    border-bottom: 0;
  }

  .item-row.is-failed {
    background: var(--color-error-row);
  }

  .item-main {
    display: flex;
    align-items: flex-start;
    gap: 0.65rem;
    min-width: 0;
    flex: 1;
  }

  .platform-icon {
    color: var(--color-ink-muted);
    margin-top: 2px;
    flex-shrink: 0;
  }

  .item-text {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .item-title {
    margin: 0;
    font-size: 0.875rem;
    font-weight: 500;
    color: var(--color-ink);
    word-break: break-word;
  }

  .item-progress {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    max-width: 320px;
  }

  .progress-track.thin {
    height: 4px;
  }

  .item-pct {
    font-size: 0.7rem;
    color: var(--color-accent-text);
    white-space: nowrap;
  }

  .item-warn {
    margin: 0;
    font-size: 0.75rem;
    color: var(--color-warn);
  }

  .item-error {
    margin: 0;
    font-size: 0.75rem;
    color: var(--color-danger);
  }

  .item-right {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    flex-wrap: wrap;
    justify-content: flex-end;
    flex-shrink: 0;
  }

  .badge {
    padding: 0.16rem 0.5rem;
    border-radius: var(--radius-chip);
    font-size: 0.72rem;
    font-weight: 500;
    border: 1px solid transparent;
  }

  .badge-ok {
    background: var(--color-ok-soft);
    color: var(--color-ok);
    border-color: var(--color-ok-border);
  }

  .badge-accent {
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    border-color: var(--color-accent-border);
  }

  .badge-danger {
    background: var(--color-danger-soft);
    color: var(--color-danger);
    border-color: var(--color-danger-border);
  }

  .badge-muted {
    background: var(--color-surface-subtle);
    color: var(--color-ink-subtle);
    border-color: var(--color-border);
  }

  .meta-pill {
    font-size: 0.7rem;
    color: var(--color-ink-muted);
    background: var(--color-surface-subtle);
    border: 1px solid var(--color-border);
    padding: 0.14rem 0.42rem;
    border-radius: var(--radius-chip);
  }

  .meta-pill.pill-warn-item {
    color: var(--color-warning-text);
    background: var(--color-warning-soft);
    border-color: var(--color-warning-border);
  }

  @media (forced-colors: active) {
    .status-dot {
      border: 1px solid CanvasText;
    }
    .status-dot.is-active,
    .status-dot.is-ok,
    .step-item.is-done .step-marker,
    .step-item.is-current .step-marker {
      forced-color-adjust: none;
      background: Highlight;
    }
    .status-dot.is-warn,
    .status-dot.is-danger {
      forced-color-adjust: none;
      background: CanvasText;
    }
    .step-marker {
      border: 1px solid CanvasText;
    }
  }

  @media (max-width: 640px) {
    .stepper {
      grid-template-columns: repeat(auto-fit, minmax(76px, 1fr));
      row-gap: 0.6rem;
    }
    .item-row {
      flex-direction: column;
      gap: 0.55rem;
    }
    .item-right {
      justify-content: flex-start;
      padding-left: 1.55rem;
    }
    .dl-actions {
      width: 100%;
      flex-direction: column;
      align-items: stretch;
      gap: 0.5rem;
    }
    .dl-btn {
      width: 100%;
    }
  }
</style>
