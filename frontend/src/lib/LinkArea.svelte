<script lang="ts">
  import type { ParsedInput } from './types';
  import { iconArchive, iconClear, iconClipboard, iconAlert } from './icons';

  interface Props {
    value: string;
    parsed: ParsedInput;
    wasmReady: boolean;
    disabled?: boolean;
    downloadEntirePlaylist: boolean;
    onPasteError?: (msg: string) => void;
  }

  let {
    value = $bindable(),
    parsed,
    wasmReady,
    disabled = false,
    downloadEntirePlaylist = $bindable(),
    onPasteError
  }: Props = $props();

  let hasInput = $derived(value.trim().length > 0);
  let totalValid = $derived(parsed.valid.length);
  let playlistRefLinks = $derived(
    parsed.valid.filter((l) => l.kind === 'video' && Boolean(l.playlist_id))
  );
  let hasEmbeddedPlaylist = $derived(playlistRefLinks.length > 0);
  let distinctPlaylistCount = $derived(
    new Set(playlistRefLinks.map((l) => l.playlist_id)).size
  );

  async function handlePaste() {
    try {
      const text = await navigator.clipboard.readText();
      if (!text.trim()) return;
      value = value.trim().length > 0 ? `${value.trim()}\n${text.trim()}` : text.trim();
    } catch {
      onPasteError?.('Clipboard permission was denied. Paste directly with Ctrl+V or Cmd+V.');
    }
  }

  function handleClear() {
    value = '';
  }
</script>

<section class="link-area" aria-label="Video links input">
  <div class="field-header">
    <label for="tydl-link-input" class="field-label">Link Area</label>
    <span class="field-hint">
      {#if wasmReady}
        Instant validation · TikTok, YouTube videos &amp; playlists
      {:else}
        TikTok, YouTube videos &amp; playlists
      {/if}
    </span>
  </div>

  <div class="textarea-shell" class:has-error={hasInput && parsed.invalid.length > 0 && totalValid === 0}>
    <textarea
      id="tydl-link-input"
      bind:value
      {disabled}
      rows="5"
      spellcheck="false"
      autocomplete="off"
      placeholder="https://youtube.com/watch?v=...&#10;https://youtube.com/playlist?list=...&#10;https://tiktok.com/@user/video/..."
      aria-describedby="link-parse-summary"
    ></textarea>

    <div class="textarea-footer">
      <div id="link-parse-summary" class="parse-chips" aria-live="polite">
        {#if !hasInput}
          <span class="chip-muted">Separate multiple links with commas or new lines</span>
        {:else}
          {#if parsed.youtube_video_count > 0}
            <span class="chip chip-ok mono">{parsed.youtube_video_count} YouTube</span>
          {/if}
          {#if parsed.youtube_playlist_count > 0}
            <span class="chip chip-accent mono">{parsed.youtube_playlist_count} Playlist{parsed.youtube_playlist_count > 1 ? 's' : ''}</span>
          {/if}
          {#if parsed.tiktok_count > 0}
            <span class="chip chip-ok mono">{parsed.tiktok_count} TikTok</span>
          {/if}
          {#if parsed.duplicate_count > 0}
            <span class="chip chip-warn mono">{parsed.duplicate_count} duplicate{parsed.duplicate_count > 1 ? 's' : ''} skipped</span>
          {/if}
          {#if parsed.invalid.length > 0}
            <span class="chip chip-danger mono">{parsed.invalid.length} invalid</span>
          {/if}
        {/if}
      </div>

      <div class="quick-actions">
        <button type="button" class="btn-ghost" onclick={handlePaste} {disabled}>
          {@html iconClipboard}
          <span>Paste</span>
        </button>
        {#if hasInput}
          <button type="button" class="btn-ghost" onclick={handleClear} {disabled}>
            {@html iconClear}
            <span>Clear</span>
          </button>
        {/if}
      </div>
    </div>
  </div>

  {#if hasInput && hasEmbeddedPlaylist}
    <div
      class="playlist-prompt"
      class:is-selected={downloadEntirePlaylist}
      role="status"
      aria-live="polite"
    >
      <div class="playlist-copy">
        <span class="playlist-icon">{@html iconArchive}</span>
        <span>
          {#if downloadEntirePlaylist}
            Entire playlist selected ({distinctPlaylistCount} playlist{distinctPlaylistCount > 1 ? 's' : ''}) — all videos will be packaged into one ZIP.
          {:else}
            Playlist detected in this link. Download the entire playlist as a ZIP?
          {/if}
        </span>
      </div>
      <button
        type="button"
        class={downloadEntirePlaylist ? 'btn-ghost playlist-toggle' : 'btn-playlist'}
        aria-pressed={downloadEntirePlaylist}
        onclick={() => (downloadEntirePlaylist = !downloadEntirePlaylist)}
        {disabled}
      >
        {downloadEntirePlaylist ? 'Single video only' : 'Download entire playlist'}
      </button>
    </div>
  {/if}

  {#if hasInput && parsed.invalid.length > 0}
    <ul class="invalid-list" aria-label="Invalid links">
      {#each parsed.invalid.slice(0, 4) as item}
        <li>
          <span class="invalid-icon">{@html iconAlert}</span>
          <span class="invalid-raw mono">{item.raw}</span>
          <span class="invalid-reason">{item.reason}</span>
        </li>
      {/each}
      {#if parsed.invalid.length > 4}
        <li class="invalid-more">And {parsed.invalid.length - 4} more invalid entries.</li>
      {/if}
    </ul>
  {/if}
</section>

<style>
  .link-area {
    display: flex;
    flex-direction: column;
    gap: 0.625rem;
  }

  .field-header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 0.75rem;
    flex-wrap: wrap;
  }

  .field-label {
    font-size: 0.875rem;
    font-weight: 600;
    color: var(--color-ink);
  }

  .field-hint {
    font-size: 0.78125rem;
    color: var(--color-ink-subtle);
  }

  .textarea-shell {
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    overflow: hidden;
    transition: border-color 160ms var(--ease-out-expo), box-shadow 160ms var(--ease-out-expo);
  }

  .textarea-shell:focus-within {
    border-color: var(--color-accent);
    box-shadow: 0 0 0 3px rgba(29, 78, 216, 0.12);
  }

  .textarea-shell.has-error {
    border-color: var(--color-danger);
  }

  textarea {
    display: block;
    width: 100%;
    min-height: 152px;
    padding: 0.95rem 1.05rem;
    border: 0;
    resize: vertical;
    background: transparent;
    color: var(--color-ink);
    font-family: var(--font-mono);
    font-size: 0.84375rem;
    line-height: 1.6;
    caret-color: var(--color-accent);
  }

  textarea::placeholder {
    color: var(--color-ink-subtle);
    opacity: 0.78;
  }

  textarea:focus {
    outline: none;
  }

  textarea:disabled {
    background: var(--color-surface-subtle);
    color: var(--color-ink-muted);
  }

  .textarea-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.55rem 0.75rem 0.55rem 1rem;
    border-top: 1px solid var(--color-border);
    background: var(--color-surface-subtle);
    flex-wrap: wrap;
  }

  .parse-chips {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    flex-wrap: wrap;
    min-height: 24px;
  }

  .chip-muted {
    font-size: 0.76rem;
    color: var(--color-ink-subtle);
  }

  .chip {
    display: inline-flex;
    align-items: center;
    padding: 0.15rem 0.5rem;
    border-radius: var(--radius-chip);
    font-size: 0.72rem;
    font-weight: 500;
    border: 1px solid transparent;
  }

  .chip-ok {
    background: var(--color-ok-soft);
    color: var(--color-ok);
    border-color: var(--color-ok-border);
  }

  .chip-accent {
    background: var(--color-accent-soft);
    color: var(--color-accent);
    border-color: var(--color-accent-border);
  }

  .chip-warn {
    background: var(--color-warn-soft);
    color: var(--color-warn);
    border-color: var(--color-warn-border);
  }

  .chip-danger {
    background: var(--color-danger-soft);
    color: var(--color-danger);
    border-color: var(--color-danger-border);
  }

  .quick-actions {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    margin-left: auto;
  }

  .playlist-prompt {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.65rem 0.85rem;
    border: 1px solid var(--color-accent-border);
    border-radius: var(--radius-control);
    background: var(--color-accent-soft);
    color: var(--color-ink);
    font-size: 0.8125rem;
    flex-wrap: wrap;
    transition: background-color 160ms var(--ease-out-expo), border-color 160ms var(--ease-out-expo);
  }

  .playlist-prompt.is-selected {
    border-color: var(--color-ok-border);
    background: var(--color-ok-soft);
    color: #065f46;
  }

  .playlist-copy {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
  }

  .playlist-icon {
    display: inline-flex;
    color: var(--color-accent);
    flex-shrink: 0;
  }

  .playlist-prompt.is-selected .playlist-icon {
    color: var(--color-ok);
  }

  .btn-playlist {
    display: inline-flex;
    align-items: center;
    min-height: 32px;
    padding: 0 0.75rem;
    border: 1px solid var(--color-accent);
    border-radius: var(--radius-chip);
    background: var(--color-accent);
    color: #ffffff;
    font-size: 0.78125rem;
    font-weight: 600;
    white-space: nowrap;
    transition: background-color 150ms var(--ease-out-expo), border-color 150ms var(--ease-out-expo);
  }

  .btn-playlist:hover:not(:disabled) {
    background: var(--color-accent-hover);
    border-color: var(--color-accent-hover);
  }

  .playlist-toggle {
    white-space: nowrap;
  }

  .invalid-list {
    list-style: none;
    margin: 0;
    padding: 0.65rem 0.85rem;
    border: 1px solid var(--color-danger-border);
    border-radius: var(--radius-control);
    background: var(--color-danger-soft);
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    font-size: 0.78125rem;
    color: var(--color-danger);
  }

  .invalid-list li {
    display: flex;
    align-items: baseline;
    gap: 0.45rem;
    flex-wrap: wrap;
  }

  .invalid-icon {
    display: inline-flex;
    transform: translateY(2px);
    flex-shrink: 0;
  }

  .invalid-raw {
    font-weight: 500;
    word-break: break-all;
  }

  .invalid-reason {
    color: #7f1d1d;
  }

  .invalid-more {
    color: #7f1d1d;
    font-style: italic;
  }

  @media (max-width: 640px) {
    textarea {
      font-size: 0.78125rem;
      min-height: 132px;
      padding: 0.85rem 0.9rem;
    }
    .textarea-footer {
      padding: 0.5rem 0.75rem;
    }
  }
</style>
