<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { iconCheck, iconMoon, iconSun } from './icons';
  import {
    COLOR_THEMES,
    findThemeOption,
    type AppearanceMode,
    type ColorThemeId
  } from './theme';

  interface Props {
    mode: AppearanceMode;
    theme: ColorThemeId;
    onSelectMode: (mode: AppearanceMode) => void;
    onSelectTheme: (theme: ColorThemeId) => void;
  }

  let { mode, theme, onSelectMode, onSelectTheme }: Props = $props();

  let open = $state(false);
  let containerEl = $state<HTMLDivElement | null>(null);
  let triggerEl = $state<HTMLButtonElement | null>(null);

  let activeOption = $derived(findThemeOption(theme));
  let activeSwatch = $derived(mode === 'dark' ? activeOption.darkSwatch : activeOption.lightSwatch);

  function toggleMenu() {
    open = !open;
  }

  function closeMenu(returnFocus = false) {
    open = false;
    if (returnFocus) triggerEl?.focus();
  }

  function handleWindowPointerDown(event: PointerEvent) {
    if (!open || !containerEl) return;
    if (event.target instanceof Node && !containerEl.contains(event.target)) {
      closeMenu(false);
    }
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (open && event.key === 'Escape') {
      event.preventDefault();
      closeMenu(true);
    }
  }

  function handleFocusOut(event: FocusEvent) {
    if (!open || !containerEl) return;
    const next = event.relatedTarget;
    if (next instanceof Node && !containerEl.contains(next)) {
      closeMenu(false);
    }
  }

  onMount(() => {
    window.addEventListener('pointerdown', handleWindowPointerDown, true);
    window.addEventListener('keydown', handleWindowKeydown);
  });

  onDestroy(() => {
    window.removeEventListener('pointerdown', handleWindowPointerDown, true);
    window.removeEventListener('keydown', handleWindowKeydown);
  });
</script>

<div class="theme-control" bind:this={containerEl} onfocusout={handleFocusOut}>
  <button
    bind:this={triggerEl}
    type="button"
    class="theme-trigger"
    title="Appearance and color theme"
    aria-label={`Appearance: ${mode} mode, ${activeOption.label} theme`}
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={open ? 'tydl-theme-popover' : undefined}
    onclick={toggleMenu}
  >
    <span
      class="trigger-swatch"
      style={`background-color: ${activeSwatch}; --ring-hint: ${activeOption.ringHint};`}
      aria-hidden="true"
    ></span>
    <span class="trigger-icon" aria-hidden="true">
      {@html mode === 'dark' ? iconMoon : iconSun}
    </span>
  </button>

  {#if open}
    <div
      id="tydl-theme-popover"
      class="theme-popover"
      role="dialog"
      aria-modal="false"
      aria-label="Appearance and color theme"
    >
      <div class="pop-section">
        <span class="pop-label">Appearance</span>
        <div class="mode-toggle" role="group" aria-label="Appearance mode">
          <button
            type="button"
            class="mode-btn"
            class:is-active={mode === 'light'}
            aria-pressed={mode === 'light'}
            onclick={() => onSelectMode('light')}
          >
            {@html iconSun}
            <span>Light</span>
          </button>
          <button
            type="button"
            class="mode-btn"
            class:is-active={mode === 'dark'}
            aria-pressed={mode === 'dark'}
            onclick={() => onSelectMode('dark')}
          >
            {@html iconMoon}
            <span>Dark</span>
          </button>
        </div>
      </div>

      <div class="pop-divider"></div>

      <div class="pop-section">
        <span class="pop-label">Color theme</span>
        <div class="swatch-grid" role="group" aria-label="Color theme">
          {#each COLOR_THEMES as option (option.id)}
            {@const isSelected = theme === option.id}
            {@const swatchColor = mode === 'dark' ? option.darkSwatch : option.lightSwatch}
            {@const swatchContrast = mode === 'dark' ? option.darkContrast : option.lightContrast}
            <button
              type="button"
              class="swatch-btn"
              class:is-default={option.id === 'default'}
              class:is-active={isSelected}
              aria-pressed={isSelected}
              onclick={() => onSelectTheme(option.id)}
            >
              <span
                class="swatch-dot"
                style={`background-color: ${swatchColor}; --ring-hint: ${option.ringHint};`}
                aria-hidden="true"
              >
                {#if isSelected}
                  <span class="swatch-check" style={`color: ${swatchContrast};`}>{@html iconCheck}</span>
                {/if}
              </span>
              <span class="swatch-name">{option.label}</span>
            </button>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .theme-control {
    position: relative;
    display: inline-flex;
  }

  .theme-trigger {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    min-height: 36px;
    padding: 0 0.65rem;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-chip);
    background: var(--color-surface);
    color: var(--color-text-secondary);
    transition: border-color 150ms var(--ease-out-expo),
      background-color 150ms var(--ease-out-expo),
      color 150ms var(--ease-out-expo);
  }

  .theme-trigger:hover {
    border-color: var(--color-focus);
    color: var(--color-text);
    background: var(--color-surface-secondary);
  }

  .trigger-swatch {
    width: 11px;
    height: 11px;
    border-radius: 999px;
    border: 1px solid var(--ring-hint, transparent);
    flex-shrink: 0;
  }

  .trigger-icon {
    display: inline-flex;
    align-items: center;
  }

  .theme-popover {
    position: absolute;
    top: calc(100% + 0.5rem);
    inset-inline-end: 0;
    z-index: 40;
    width: 300px;
    max-width: calc(100vw - 2rem);
    max-height: min(420px, calc(100vh - 5rem));
    overflow-y: auto;
    padding: 0.9rem;
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sheet);
    background: var(--color-surface);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 0.85rem;
    animation: pop-in 160ms var(--ease-out-expo);
  }

  @keyframes pop-in {
    from {
      opacity: 0;
      transform: translateY(-4px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .pop-section {
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
  }

  .pop-label {
    font-size: 0.72rem;
    font-weight: 600;
    color: var(--color-text-subtle);
    letter-spacing: 0.02em;
    text-transform: uppercase;
  }

  .pop-divider {
    height: 1px;
    background: var(--color-divider);
  }

  .mode-toggle {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    padding: 3px;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-secondary);
    gap: 3px;
  }

  .mode-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.4rem;
    min-height: 34px;
    padding: 0 0.65rem;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--color-text-secondary);
    font-size: 0.8125rem;
    font-weight: 600;
    transition: background-color 150ms var(--ease-out-expo),
      color 150ms var(--ease-out-expo),
      border-color 150ms var(--ease-out-expo);
  }

  .mode-btn:hover:not(.is-active) {
    color: var(--color-text);
    background: var(--color-surface-hover);
  }

  .mode-btn.is-active {
    background: var(--color-surface);
    color: var(--color-accent-text);
    border-color: var(--color-accent-border);
    box-shadow: var(--shadow-control);
  }

  .swatch-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.4rem;
  }

  .swatch-btn {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 38px;
    padding: 0.35rem 0.5rem;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-chip);
    background: var(--color-surface-secondary);
    color: var(--color-text);
    font-size: 0.8rem;
    font-weight: 500;
    text-align: left;
    transition: border-color 150ms var(--ease-out-expo),
      background-color 150ms var(--ease-out-expo);
  }

  .swatch-btn.is-default {
    grid-column: 1 / -1;
  }

  .swatch-btn:hover:not(.is-active) {
    border-color: var(--color-focus);
    background: var(--color-surface);
  }

  .swatch-btn.is-active {
    border-color: var(--color-accent-strong);
    background: var(--color-accent-soft);
    color: var(--color-accent-text);
    font-weight: 600;
  }

  .swatch-dot {
    width: 18px;
    height: 18px;
    border-radius: 999px;
    border: 1px solid var(--ring-hint, transparent);
    display: grid;
    place-items: center;
    flex-shrink: 0;
  }

  .swatch-check {
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .swatch-check :global(svg) {
    width: 11px;
    height: 11px;
  }

  .swatch-name {
    line-height: 1.25;
  }

  @media (pointer: coarse) {
    .theme-trigger,
    .mode-btn,
    .swatch-btn {
      min-height: 44px;
    }
  }

  @media (forced-colors: active) {
    .trigger-swatch,
    .swatch-dot {
      forced-color-adjust: none;
      border: 1px solid CanvasText;
    }
    .mode-btn.is-active,
    .swatch-btn.is-active {
      border: 2px solid Highlight;
    }
  }

  @media (max-width: 480px) {
    .theme-popover {
      width: 292px;
      padding: 0.8rem;
    }
  }
</style>
