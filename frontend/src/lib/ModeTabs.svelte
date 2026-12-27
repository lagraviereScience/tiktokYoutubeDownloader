<script lang="ts">
  export type InterfaceMode = 'basic' | 'advanced';

  interface Props {
    mode: InterfaceMode;
    disabled?: boolean;
  }

  let { mode = $bindable(), disabled = false }: Props = $props();

  const tabs: { id: InterfaceMode; label: string }[] = [
    { id: 'basic', label: 'Basic' },
    { id: 'advanced', label: 'Advanced' }
  ];

  let tabButtons: (HTMLButtonElement | null)[] = [null, null];

  function selectTab(next: InterfaceMode) {
    if (disabled) return;
    mode = next;
  }

  function handleKeydown(event: KeyboardEvent, index: number) {
    if (disabled) return;
    if (event.key === 'ArrowRight') {
      event.preventDefault();
      const nextIndex = (index + 1) % tabs.length;
      mode = tabs[nextIndex].id;
      tabButtons[nextIndex]?.focus();
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      const nextIndex = (index - 1 + tabs.length) % tabs.length;
      mode = tabs[nextIndex].id;
      tabButtons[nextIndex]?.focus();
    } else if (event.key === 'Home') {
      event.preventDefault();
      mode = tabs[0].id;
      tabButtons[0]?.focus();
    } else if (event.key === 'End') {
      event.preventDefault();
      mode = tabs[tabs.length - 1].id;
      tabButtons[tabs.length - 1]?.focus();
    }
  }
</script>

<div class="mode-tabs-wrap">
  <div class="mode-tabs" role="tablist" aria-label="Interface mode">
    {#each tabs as tab, idx (tab.id)}
      {@const active = mode === tab.id}
      <button
        bind:this={tabButtons[idx]}
        type="button"
        id={`tydl-tab-${tab.id}`}
        role="tab"
        aria-selected={active}
        aria-controls={`tydl-panel-${tab.id}`}
        tabindex={active ? 0 : -1}
        class="mode-tab"
        class:is-active={active}
        onclick={() => selectTab(tab.id)}
        onkeydown={(e) => handleKeydown(e, idx)}
        {disabled}
      >
        {tab.label}
      </button>
    {/each}
  </div>
</div>

<style>
  .mode-tabs-wrap {
    display: flex;
    justify-content: center;
  }

  .mode-tabs {
    display: inline-grid;
    grid-template-columns: repeat(2, minmax(112px, 1fr));
    padding: 3px;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-subtle);
    gap: 3px;
  }

  .mode-tab {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 40px;
    padding: 0 1.25rem;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    font-family: var(--font-display);
    font-size: 0.875rem;
    font-weight: 600;
    letter-spacing: -0.01em;
    color: var(--color-ink-muted);
    transition: background-color 160ms var(--ease-out-expo),
      color 160ms var(--ease-out-expo),
      border-color 160ms var(--ease-out-expo),
      box-shadow 160ms var(--ease-out-expo);
  }

  .mode-tab:hover:not(:disabled):not(.is-active) {
    color: var(--color-text);
    background: var(--color-surface-hover);
  }

  .mode-tab.is-active {
    background: var(--color-surface);
    color: var(--color-accent-text);
    border-color: var(--color-accent-strong);
    box-shadow: var(--shadow-control), inset 0 -2px 0 var(--color-accent-strong);
  }

  @media (pointer: coarse) {
    .mode-tab {
      min-height: 44px;
    }
  }

  @media (forced-colors: active) {
    .mode-tab.is-active {
      border: 2px solid Highlight;
    }
  }

  @media (max-width: 480px) {
    .mode-tabs-wrap {
      width: 100%;
    }
    .mode-tabs {
      width: 100%;
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
</style>
