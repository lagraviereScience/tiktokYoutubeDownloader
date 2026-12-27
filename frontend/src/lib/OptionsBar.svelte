<script lang="ts">
  import AudioOnlyToggle from './AudioOnlyToggle.svelte';
  import type { AudioFormat, QualityPreset } from './types';
  import { estimateBudget, parseMaxSizeInput } from './wasm';

  interface Props {
    quality: QualityPreset;
    maxSizeRaw: string | number | null;
    audioOnly: boolean;
    audioFormat: AudioFormat;
    maxSizeError?: string | null;
    disabled?: boolean;
    onAudioOnlyChange?: (checked: boolean) => void;
    onMaxSizeBadInput?: (bad: boolean) => void;
    onMaxSizeEdit?: () => void;
  }

  let {
    quality = $bindable(),
    maxSizeRaw = $bindable(),
    audioOnly = $bindable(),
    audioFormat = $bindable(),
    maxSizeError = null,
    disabled = false,
    onAudioOnlyChange,
    onMaxSizeBadInput,
    onMaxSizeEdit
  }: Props = $props();

  const presets: { value: QualityPreset; label: string; detail: string; audioDetail: string }[] = [
    { value: 'original', label: 'Original', detail: 'No convert', audioDetail: 'Best copy' },
    { value: 'small', label: 'Small', detail: '480p max', audioDetail: 'Standard' },
    { value: 'normal', label: 'Normal', detail: '720p max', audioDetail: 'Balanced' },
    { value: 'high', label: 'High', detail: '1080p max', audioDetail: 'High' }
  ];

  let maxSizeDisabled = $derived(disabled || audioOnly);
  let radioButtons: (HTMLButtonElement | null)[] = [null, null, null, null];

  function handleRadioKeydown(event: KeyboardEvent, index: number) {
    if (disabled) return;
    let nextIndex = -1;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
      nextIndex = (index + 1) % presets.length;
    } else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
      nextIndex = (index - 1 + presets.length) % presets.length;
    } else if (event.key === 'Home') {
      nextIndex = 0;
    } else if (event.key === 'End') {
      nextIndex = presets.length - 1;
    }
    if (nextIndex >= 0) {
      event.preventDefault();
      quality = presets[nextIndex].value;
      radioButtons[nextIndex]?.focus();
    }
  }

  let budgetPreview = $derived.by(() => {
    if (audioOnly) return null;
    const mb = parseMaxSizeInput(maxSizeRaw);
    if (mb === null || !Number.isFinite(mb) || mb < 0.5) return null;
    return estimateBudget(mb, 60, quality);
  });
</script>

<div class="options-stack">
  <AudioOnlyToggle
    bind:checked={audioOnly}
    bind:audioFormat
    {disabled}
    id="tydl-audio-only-adv"
    onChange={onAudioOnlyChange}
  />

  <div class="options-rail">
    <div class="option-group">
      <div id="tydl-quality-legend" class="option-label">
        {audioOnly ? 'Preferred audio quality' : 'Video quality'}
      </div>
      <div
        class="segmented"
        role="radiogroup"
        aria-labelledby="tydl-quality-legend"
        aria-describedby="tydl-quality-note"
        aria-disabled={disabled || undefined}
      >
        {#each presets as p, idx (p.value)}
          <button
            bind:this={radioButtons[idx]}
            type="button"
            role="radio"
            aria-checked={quality === p.value}
            tabindex={quality === p.value ? 0 : -1}
            class="seg-btn"
            class:is-active={quality === p.value}
            {disabled}
            onclick={() => (quality = p.value)}
            onkeydown={(e) => handleRadioKeydown(e, idx)}
          >
            <span class="seg-title">{p.label}</span><span class="sr-only">, </span>
            <span class="seg-detail mono">{audioOnly ? p.audioDetail : p.detail}</span>
          </button>
        {/each}
      </div>
      <p id="tydl-quality-note" class="option-note">
        {#if audioOnly}
          Used only when converting lossy formats (M4A, MP3, Opus). WAV and FLAC stay uncompressed/lossless.
        {:else if quality === 'original'}
          Best compatible MP4 (H.264, up to 1080p on YouTube). Remuxes or transcodes only if needed.
        {:else}
          Never upscaled beyond the source resolution.
        {/if}
      </p>
    </div>

    <div class="option-group" class:is-field-disabled={audioOnly}>
      <label for="tydl-max-size" class="option-label">
        Maximum size per video (MB) <span class="label-optional">(optional)</span>
      </label>
      <div
        class="size-input-wrap"
        class:has-error={!audioOnly && Boolean(maxSizeError)}
        class:is-disabled={maxSizeDisabled}
      >
        <input
          id="tydl-max-size"
          type="number"
          inputmode="decimal"
          min="0.5"
          max="10000"
          step="0.5"
          placeholder="e.g. 5"
          bind:value={maxSizeRaw}
          oninput={(e) => {
            onMaxSizeBadInput?.(e.currentTarget.validity.badInput);
            onMaxSizeEdit?.();
          }}
          disabled={maxSizeDisabled}
          aria-invalid={!audioOnly && Boolean(maxSizeError) ? true : undefined}
          aria-describedby={!audioOnly && maxSizeError ? 'max-size-hint max-size-error' : 'max-size-hint'}
        />
        <span class="size-unit mono" aria-hidden="true">MB</span>
      </div>
      {#if !audioOnly && maxSizeError}
        <p id="max-size-error" class="option-error" role="status">
          Error: {maxSizeError}
        </p>
      {/if}
      <p id="max-size-hint" class="option-note">
        {#if audioOnly}
          Maximum video size is only available for video downloads. Your value is saved for video mode.
        {:else if budgetPreview && budgetPreview.feasible}
          {quality === 'original' ? 'Size cap applies only if a video exceeds it (per video)' : 'Per video (total/ZIP may be larger)'} · 1 min clip: audio <span class="mono">{Math.round(budgetPreview.audio_bps / 1000)}k</span>, video <span class="mono">{Math.round(budgetPreview.video_bps / 1000)}k</span>
        {:else if budgetPreview && !budgetPreview.feasible}
          {budgetPreview.infeasibility_reason}
        {:else}
          Each video is compressed independently to stay within this size. The total download or ZIP archive may be larger.
        {/if}
      </p>
    </div>
  </div>
</div>

<style>
  .options-stack {
    display: flex;
    flex-direction: column;
    gap: 1.15rem;
  }

  .options-rail {
    display: grid;
    grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr);
    gap: 1.25rem;
    align-items: start;
  }

  .option-label {
    display: block;
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1.35;
    color: var(--color-text);
    padding: 0;
    margin: 0 0 0.5rem;
  }

  .is-field-disabled .option-label,
  .is-field-disabled .label-optional {
    color: var(--color-disabled-text);
  }

  .option-group {
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .option-note {
    margin: 0.5rem 0 0;
    min-height: 4.2em;
    font-size: 0.76rem;
    color: var(--color-text-subtle);
    line-height: 1.4;
  }

  .label-optional {
    font-weight: 400;
    color: var(--color-text-subtle);
  }

  .segmented {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    padding: 3px;
    min-height: 52px;
    height: auto;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-secondary);
    gap: 3px;
  }

  .seg-btn {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.1rem;
    height: 100%;
    padding: 0.25rem 0.5rem;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--color-text-secondary);
    transition: background-color 160ms var(--ease-out-expo),
      color 160ms var(--ease-out-expo),
      border-color 160ms var(--ease-out-expo),
      box-shadow 160ms var(--ease-out-expo);
  }

  .seg-btn:hover:not(:disabled):not(.is-active) {
    color: var(--color-text);
    background: var(--color-surface-hover);
  }

  .seg-btn.is-active {
    background: var(--color-surface);
    color: var(--color-accent-text);
    border-color: var(--color-accent-strong);
    box-shadow: var(--shadow-control), inset 0 -2px 0 var(--color-accent-strong);
  }

  @media (forced-colors: active) {
    .seg-btn.is-active {
      border: 2px solid Highlight;
    }
    .size-input-wrap:has(input:focus-visible) {
      outline: 2px solid Highlight;
    }
  }

  .seg-title {
    font-size: 0.84375rem;
    font-weight: 600;
    line-height: 1.15;
  }

  .seg-detail {
    font-size: 0.7rem;
    color: var(--color-text-subtle);
    line-height: 1.15;
  }

  .seg-btn:disabled {
    color: var(--color-disabled-text);
    cursor: not-allowed;
  }

  .seg-btn.is-active .seg-detail {
    color: var(--color-accent-text);
  }

  .size-input-wrap {
    display: flex;
    align-items: stretch;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    min-height: 52px;
    height: auto;
    transition: border-color 160ms var(--ease-out-expo),
      background-color 160ms var(--ease-out-expo);
  }

  .size-input-wrap:has(input:focus-visible):not(.is-disabled) {
    border-color: var(--color-focus);
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  .size-input-wrap.has-error {
    border-color: var(--color-error);
  }

  .size-input-wrap.is-disabled {
    background: var(--color-disabled-bg);
    border-color: var(--color-disabled-border);
    cursor: not-allowed;
  }

  input {
    width: 100%;
    border: 0;
    padding: 0.65rem 0.9rem;
    background: transparent;
    font-family: var(--font-mono);
    font-size: 0.9375rem;
    font-variant-numeric: tabular-nums;
    color: var(--color-text);
    caret-color: var(--color-accent);
  }

  input:disabled {
    color: var(--color-disabled-text);
    cursor: not-allowed;
    -webkit-text-fill-color: var(--color-disabled-text);
  }

  input::placeholder {
    color: var(--color-text-subtle);
    font-family: var(--font-sans);
    font-size: 0.875rem;
  }

  input:disabled::placeholder {
    color: var(--color-disabled-text);
    -webkit-text-fill-color: var(--color-disabled-text);
  }

  input:focus {
    outline: none;
  }

  .size-unit {
    padding: 0 0.9rem;
    align-self: stretch;
    display: flex;
    align-items: center;
    background: var(--color-surface-secondary);
    border-left: 1px solid var(--color-border);
    border-start-end-radius: calc(var(--radius-control) - 1px);
    border-end-end-radius: calc(var(--radius-control) - 1px);
    color: var(--color-text-secondary);
    font-size: 0.8125rem;
    font-weight: 500;
  }

  .size-input-wrap.is-disabled .size-unit {
    background: var(--color-disabled-bg);
    border-left-color: var(--color-disabled-border);
    color: var(--color-disabled-text);
  }

  .option-error {
    margin: 0.45rem 0 0;
    font-size: 0.78rem;
    font-weight: 500;
    color: var(--color-error);
    line-height: 1.4;
  }

  .note-danger {
    color: var(--color-error);
  }

  @media (max-width: 760px) {
    .options-rail {
      grid-template-columns: 1fr;
      gap: 1rem;
    }
    .option-note {
      min-height: 2.8em;
    }
    .segmented {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      height: auto;
    }
    .seg-btn {
      min-height: 44px;
    }
  }
</style>
