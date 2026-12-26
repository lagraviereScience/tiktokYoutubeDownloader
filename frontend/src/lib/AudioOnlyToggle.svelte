<script lang="ts">
  import { iconAudio } from './icons';

  interface Props {
    checked: boolean;
    disabled?: boolean;
    compact?: boolean;
    id?: string;
    onChange?: (checked: boolean) => void;
  }

  let {
    checked = $bindable(),
    disabled = false,
    compact = false,
    id = 'tydl-audio-only',
    onChange
  }: Props = $props();

  const descId = $derived(`${id}-desc`);
</script>

<div class="audio-toggle-wrap" class:is-compact={compact} class:is-disabled={disabled}>
  <label for={id} class="audio-toggle-label" class:is-active={checked}>
    <span class="audio-icon" aria-hidden="true">{@html iconAudio}</span>
    <span class="audio-copy">
      <span class="audio-title">Audio only</span>
      {#if !compact}
        <span id={descId} class="audio-desc">
          Extract the best audio track without downloading video (M4A, MP3, Opus, OGG, or FLAC).
        </span>
      {:else}
        <span id={descId} class="sr-only">
          Extract the best audio track without downloading video.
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
</div>

<style>
  .audio-toggle-wrap {
    width: 100%;
  }

  .audio-toggle-wrap.is-compact {
    display: flex;
    justify-content: center;
  }

  .audio-toggle-label {
    display: flex;
    align-items: center;
    gap: 0.7rem;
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

  .audio-toggle-wrap.is-compact .audio-toggle-label {
    padding: 0.45rem 0.85rem;
    gap: 0.6rem;
    background: var(--color-surface-secondary);
  }

  .audio-toggle-label:hover:not(:has(.switch-input:disabled)) {
    border-color: var(--color-border-strong);
  }

  .audio-toggle-label.is-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent-border);
  }

  .audio-toggle-wrap.is-disabled .audio-toggle-label {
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
    transition: color 160ms var(--ease-out-expo);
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
  }

  .audio-toggle-label.is-active .audio-title {
    color: var(--color-accent-text);
  }

  .audio-desc {
    font-size: 0.76rem;
    line-height: 1.35;
    color: var(--color-text-secondary);
  }

  .audio-toggle-wrap.is-disabled .audio-title,
  .audio-toggle-wrap.is-disabled .audio-desc,
  .audio-toggle-wrap.is-disabled .audio-icon {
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
</style>
