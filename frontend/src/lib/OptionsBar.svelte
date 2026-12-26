<script lang="ts">
  import type { QualityPreset } from './types';
  import { estimateBudget } from './wasm';

  interface Props {
    quality: QualityPreset;
    maxSizeRaw: string;
    maxSizeError: string | null;
    disabled?: boolean;
  }

  let {
    quality = $bindable(),
    maxSizeRaw = $bindable(),
    maxSizeError = null,
    disabled = false
  }: Props = $props();

  const presets: { value: QualityPreset; label: string; detail: string }[] = [
    { value: 'small', label: 'Small', detail: '480p max' },
    { value: 'normal', label: 'Normal', detail: '720p max' },
    { value: 'high', label: 'High', detail: '1080p max' }
  ];

  let budgetPreview = $derived.by(() => {
    const trimmed = maxSizeRaw.trim();
    if (!trimmed) return null;
    const mb = Number(trimmed);
    if (!Number.isFinite(mb) || mb < 0.5) return null;
    return estimateBudget(mb, 60, quality);
  });
</script>

<div class="options-rail">
  <fieldset class="option-group" {disabled}>
    <legend class="option-label">Video quality</legend>
    <div class="segmented" role="radiogroup" aria-label="Video quality">
      {#each presets as p}
        <button
          type="button"
          role="radio"
          aria-checked={quality === p.value}
          class="seg-btn"
          class:is-active={quality === p.value}
          onclick={() => (quality = p.value)}
        >
          <span class="seg-title">{p.label}</span>
          <span class="seg-detail mono">{p.detail}</span>
        </button>
      {/each}
    </div>
    <p class="option-note">Never upscaled beyond the source resolution.</p>
  </fieldset>

  <div class="option-group">
    <label for="tydl-max-size" class="option-label">
      Maximum size per video <span class="label-optional">(optional)</span>
    </label>
    <div class="size-input-wrap" class:has-error={Boolean(maxSizeError)}>
      <input
        id="tydl-max-size"
        type="number"
        inputmode="decimal"
        min="0.5"
        max="10000"
        step="0.5"
        placeholder="e.g. 9"
        bind:value={maxSizeRaw}
        {disabled}
        aria-invalid={Boolean(maxSizeError)}
        aria-describedby="max-size-hint"
      />
      <span class="size-unit mono" aria-hidden="true">MB</span>
    </div>
    <p id="max-size-hint" class="option-note" class:note-danger={Boolean(maxSizeError)}>
      {#if maxSizeError}
        {maxSizeError}
      {:else if budgetPreview && budgetPreview.feasible}
        Hard cap · for a 1 min clip: audio <span class="mono">{Math.round(budgetPreview.audio_bps / 1000)}k</span>, video <span class="mono">{Math.round(budgetPreview.video_bps / 1000)}k</span>
      {:else if budgetPreview && !budgetPreview.feasible}
        {budgetPreview.infeasibility_reason}
      {:else}
        Hard upper limit per MP4. Audio quality is reserved first.
      {/if}
    </p>
  </div>
</div>

<style>
  .options-rail {
    display: grid;
    grid-template-columns: minmax(0, 1.15fr) minmax(0, 1fr);
    gap: 1.25rem;
    align-items: start;
  }

  .option-label {
    display: block;
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1.35;
    color: var(--color-ink);
    padding: 0;
    margin: 0 0 0.5rem;
  }

  .option-group {
    border: 0;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
  }

  .option-note {
    margin: 0.5rem 0 0;
    font-size: 0.76rem;
    color: var(--color-ink-subtle);
    line-height: 1.4;
  }

  .label-optional {
    font-weight: 400;
    color: var(--color-ink-subtle);
  }

  .segmented {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    padding: 3px;
    height: 52px;
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface-subtle);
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
    color: var(--color-ink-muted);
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
    border-color: var(--color-accent-border);
    box-shadow: var(--shadow-control);
  }

  .seg-title {
    font-size: 0.84375rem;
    font-weight: 600;
    line-height: 1.15;
  }

  .seg-detail {
    font-size: 0.7rem;
    color: var(--color-ink-subtle);
    line-height: 1.15;
  }

  .seg-btn.is-active .seg-detail {
    color: var(--color-accent-text);
  }

  .size-input-wrap {
    display: flex;
    align-items: center;
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    height: 52px;
    overflow: hidden;
    transition: border-color 160ms var(--ease-out-expo), box-shadow 160ms var(--ease-out-expo);
  }

  .size-input-wrap:focus-within {
    border-color: var(--color-focus);
    box-shadow: 0 0 0 3px var(--color-focus-ring);
  }

  .size-input-wrap.has-error {
    border-color: var(--color-danger);
  }

  input {
    width: 100%;
    border: 0;
    padding: 0.65rem 0.9rem;
    background: transparent;
    font-family: var(--font-mono);
    font-size: 0.9375rem;
    font-variant-numeric: tabular-nums;
    color: var(--color-ink);
    caret-color: var(--color-accent);
  }

  input::placeholder {
    color: var(--color-ink-subtle);
    font-family: var(--font-sans);
    font-size: 0.875rem;
  }

  input:focus {
    outline: none;
  }

  .size-unit {
    padding: 0 0.9rem;
    align-self: stretch;
    display: flex;
    align-items: center;
    background: var(--color-surface-subtle);
    border-left: 1px solid var(--color-border);
    color: var(--color-ink-muted);
    font-size: 0.8125rem;
    font-weight: 500;
  }

  .note-danger {
    color: var(--color-danger);
  }

  @media (max-width: 640px) {
    .options-rail {
      grid-template-columns: 1fr;
      gap: 1rem;
    }
  }
</style>
