<script lang="ts">
  import { iconAudio } from './icons';
  import type { AudioFormat } from './types';

  interface Props {
    checked: boolean;
    audioFormat: AudioFormat;
    disabled?: boolean;
    compact?: boolean;
    id?: string;
    onChange?: (checked: boolean) => void;
  }

  let {
    checked = $bindable(),
    audioFormat = $bindable(),
    disabled = false,
    compact = false,
    id = 'tydl-audio-only',
    onChange
  }: Props = $props();

  const descId = $derived(`${id}-desc`);
  const selectId = $derived(`${id}-format`);
  const formatDisabled = $derived(disabled || !checked);

  const formats: { value: AudioFormat; label: string }[] = [
    { value: 'm4a', label: 'M4A (AAC)' },
    { value: 'mp3', label: 'MP3' },
    { value: 'opus', label: 'Opus' },
    { value: 'wav', label: 'WAV' },
    { value: 'flac', label: 'FLAC' }
  ];
</script>

<div class="audio-row" class:is-compact={compact} class:is-disabled={disabled}>
  <label for={id} class="audio-toggle-label" class:is-active={checked}>
    <span class="audio-icon" aria-hidden="true">{@html iconAudio}</span>
    <span class="audio-copy">
      <span class="audio-title">Audio only</span>
      {#if !compact}
        <span id={descId} class="audio-desc">
          Extract audio without video. Preserves original stream when compatible.
        </span>
      {:else}
        <span id={descId} class="sr-only">
          Extract audio without video.
        </span>
      {/if}
    </span>
    <span class="switch-shell">
      <input
        {id}
        type="checkbox"
        role="switch"
        aria-checked={checked}
        aria-describedby={descId}
        bind:checked
        onchange={() => onChange?.(checked)}
        {disabled}
        class="switch-input"
      />
      <span class="switch-track" aria-hidden="true">
        <span class="switch-thumb"></span>
      </span>
    </span>
  </label>

  <div class="format-select-wrap">
    <label for={selectId} class="sr-only">Audio output format</label>
    <select
      id={selectId}
      class="format-select"
      bind:value={audioFormat}
      disabled={formatDisabled}
    >
      {#each formats as f (f.value)}
        <option value={f.value}>{f.label}</option>
      {/each}
    </select>
  </div>
</div>

<style>
  .audio-row {
    display: flex;
    align-items: stretch;
    gap: 0.6rem;
    width: 100%;
  }

  .audio-row.is-compact {
    justify-content: center;
    flex-wrap: wrap;
    align-items: center;
  }

  .audio-toggle-label {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    flex: 1;
    min-width: 0;
    padding: 0.7rem 0.9rem;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-secondary);
    cursor: pointer;
    user-select: none;
    transition: border-color 160ms var(--ease-out-expo),
      background-color 160ms var(--ease-out-expo),
      color 160ms var(--ease-out-expo);
  }

  .audio-row.is-compact .audio-toggle-label {
    flex: 0 0 auto;
    padding: 0.45rem 0.85rem;
    gap: 0.6rem;
  }

  .audio-toggle-label:hover:not(:has(.switch-input:disabled)) {
    border-color: var(--color-border-strong);
  }

  .audio-toggle-label.is-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent-border);
  }

  .audio-row.is-disabled .audio-toggle-label {
    background: var(--color-disabled-bg);
    border-color: var(--color-disabled-border);
    cursor: not-allowed;
  }

  .audio-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--color-text-secondary);
    flex-shrink: 0;
  }

  .audio-toggle-label.is-active .audio-icon {
    color: var(--color-accent-text);
  }

  .audio-copy {
    display: flex;
    flex-direction: column;
    gap: 0.1rem;
    min-width: 0;
    flex: 1;
  }

  .audio-title {
    font-size: 0.84375rem;
    font-weight: 600;
    line-height: 1.25;
    color: var(--color-text);
    white-space: nowrap;
  }

  .audio-toggle-label.is-active .audio-title {
    color: var(--color-accent-text);
  }

  .audio-desc {
    font-size: 0.76rem;
    line-height: 1.35;
    color: var(--color-text-secondary);
  }

  .audio-row.is-disabled .audio-title,
  .audio-row.is-disabled .audio-desc,
  .audio-row.is-disabled .audio-icon {
    color: var(--color-disabled-text);
  }

  .switch-shell {
    position: relative;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    margin-left: auto;
  }

  .switch-input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
    margin: 0;
    cursor: inherit;
  }

  .switch-track {
    width: 42px;
    height: 24px;
    border-radius: 999px;
    background: var(--color-surface);
    border: 1.5px solid var(--color-text-subtle);
    display: inline-flex;
    align-items: center;
    padding: 2px;
    transition: background-color 180ms var(--ease-out-expo),
      border-color 180ms var(--ease-out-expo);
  }

  .switch-thumb {
    width: 16px;
    height: 16px;
    border-radius: 999px;
    background: var(--color-text-secondary);
    box-shadow: var(--shadow-control);
    transform: translateX(0);
    transition: transform 180ms var(--ease-out-expo),
      background-color 180ms var(--ease-out-expo);
  }

  .switch-input:checked + .switch-track {
    background: var(--color-primary);
    border-color: var(--color-primary-border);
  }

  .switch-input:checked + .switch-track .switch-thumb {
    background: var(--color-primary-contrast);
    transform: translateX(18px);
  }

  .switch-input:focus-visible + .switch-track {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  .switch-input:disabled + .switch-track {
    background: var(--color-disabled-bg);
    border-color: var(--color-disabled-border);
  }

  .switch-input:disabled + .switch-track .switch-thumb {
    background: var(--color-disabled-text);
  }

  .format-select-wrap {
    display: flex;
    align-items: stretch;
    flex-shrink: 0;
  }

  .format-select {
    font-family: var(--font-sans);
    font-size: 0.84375rem;
    font-weight: 500;
    color: var(--color-text);
    background: var(--color-surface);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-control);
    padding: 0.45rem 0.75rem;
    min-width: 122px;
    min-height: 40px;
    cursor: pointer;
    transition: border-color 160ms var(--ease-out-expo),
      background-color 160ms var(--ease-out-expo),
      color 160ms var(--ease-out-expo);
  }

  .format-select:hover:not(:disabled) {
    border-color: var(--color-focus);
  }

  .format-select:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  .format-select:disabled {
    background: var(--color-disabled-bg);
    border-color: var(--color-disabled-border);
    color: var(--color-disabled-text);
    cursor: not-allowed;
  }

  @media (max-width: 560px) {
    .audio-row:not(.is-compact) {
      flex-direction: column;
    }
    .audio-row:not(.is-compact) .format-select {
      width: 100%;
    }
  }
</style>
