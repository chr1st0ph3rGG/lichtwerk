<script>
  import { onMount } from 'svelte';
  import { Check, Grid2X2, Image, Trash2 } from 'lucide-svelte';
  import { api } from './api.svelte.js';
  import { invalidatePreviews } from './previewCache.svelte.js';
  import { text } from './i18n.js';
  import { completionPercent, formatCount, formatStorage } from './storage.js';

  const previewProfiles = [
    {
      key: 'grid',
      label: text.gridThumbnails,
      icon: Grid2X2,
      hint: text.gridStorage,
      bytes: 'persistent_bytes',
      formats: ['webp', 'avif', 'jpeg'],
      clear: text.clearGridCache,
      warning: text.clearGridCacheWarning,
      queued: text.gridCacheQueued
    },
    {
      key: 'large',
      label: text.largePreviews,
      icon: Image,
      hint: text.largeCache,
      bytes: 'large_bytes',
      formats: ['webp', 'avif'],
      clear: text.clearLargeCache,
      warning: text.clearLargeCacheWarning,
      queued: text.largeCacheQueued
    }
  ];
  const formatLabels = { webp: 'WebP', avif: 'AVIF', jpeg: 'JPEG' };
  const defaultPreviews = {
    grid: { format: 'webp', quality: 85 },
    large: { format: 'webp', quality: 92 }
  };
  const previewEnvNames = {
    grid: { format: 'GALLERY_PREVIEW_GRID_FORMAT', quality: 'GALLERY_PREVIEW_GRID_QUALITY' },
    large: { format: 'GALLERY_PREVIEW_LARGE_FORMAT', quality: 'GALLERY_PREVIEW_LARGE_QUALITY' }
  };
  const emptyProgress = { generated: 0, missing: 0, total: 0, queued: 0, failed: 0, percent: 0 };
  const pollInterval = 4000;

  let previews = $state(null);
  let busy = $state(false);
  let error = $state('');
  let notice = $state('');
  let confirmClear = $state(null);
  let active = false;
  let loaded = false;
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let timer;
  /** @type {AbortController | undefined} */
  let monitorRequest;

  const allLocked = $derived(
    !!previews &&
      previewProfiles.every(({ key }) => ['format', 'quality'].every((field) => previews.overrides?.[key]?.[field]))
  );

  function applySettings(response) {
    previews = {
      ...response,
      progress: response.progress ?? {
        grid: { ...emptyProgress },
        large: { ...emptyProgress }
      }
    };
  }

  function applyMonitor(update) {
    if (!previews || !update) return;
    if (update.persistent_bytes !== undefined) previews.persistent_bytes = update.persistent_bytes;
    if (update.large_bytes !== undefined) previews.large_bytes = update.large_bytes;
    if (update.progress) previews.progress = update.progress;
  }

  function progressFor(key) {
    return previews?.progress?.[key] ?? emptyProgress;
  }

  function clearPoll() {
    clearTimeout(timer);
    timer = undefined;
  }

  function stopMonitor() {
    clearPoll();
    monitorRequest?.abort();
    monitorRequest = undefined;
  }

  function scheduleMonitor() {
    clearPoll();
    if (!active || !loaded || document.visibilityState === 'hidden') return;
    timer = setTimeout(refreshMonitor, pollInterval);
  }

  async function refreshMonitor() {
    if (!active || !loaded || document.visibilityState === 'hidden' || monitorRequest) return;
    const request = new AbortController();
    monitorRequest = request;
    try {
      const update = await api('/preview-progress', { signal: request.signal });
      if (!request.signal.aborted) applyMonitor(update);
    } catch {
      // Keep the latest snapshot when a background refresh fails.
    } finally {
      if (monitorRequest === request) monitorRequest = undefined;
      if (!request.signal.aborted) scheduleMonitor();
    }
  }

  function handleVisibility() {
    if (document.visibilityState === 'hidden') stopMonitor();
    else if (active && loaded) refreshMonitor();
  }

  onMount(() => {
    active = true;
    document.addEventListener('visibilitychange', handleVisibility);
    const request = new AbortController();
    api('/preview-settings', { signal: request.signal })
      .then((settings) => {
        if (request.signal.aborted) return;
        applySettings(settings);
        loaded = true;
        scheduleMonitor();
      })
      .catch((cause) => {
        if (!request.signal.aborted) error = cause.message;
      });
    return () => {
      active = false;
      loaded = false;
      document.removeEventListener('visibilitychange', handleVisibility);
      request.abort();
      stopMonitor();
    };
  });

  async function savePreviews(event) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    notice = '';
    error = '';
    stopMonitor();
    try {
      const { grid, large } = previews;
      applySettings(await api('/preview-settings', { body: { grid, large } }));
      invalidatePreviews();
      confirmClear = null;
      notice = text.previewSettingsSaved;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
      scheduleMonitor();
    }
  }

  async function resetPreviews() {
    if (busy) return;
    busy = true;
    notice = '';
    error = '';
    stopMonitor();
    try {
      const defaults = previews.defaults ?? defaultPreviews;
      applySettings(
        await api('/preview-settings', {
          body: { grid: defaults.grid, large: defaults.large }
        })
      );
      invalidatePreviews();
      confirmClear = null;
      notice = text.previewSettingsReset;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
      scheduleMonitor();
    }
  }

  function overrideHint(key, locks) {
    const names = previewEnvNames[key];
    const vars = [locks.format && names.format, locks.quality && names.quality].filter(Boolean).join(', ');
    return text.previewEnvOverride.replace('{vars}', vars);
  }

  async function clearCache(profile) {
    if (busy || confirmClear !== profile.key) return;
    busy = true;
    notice = '';
    error = '';
    stopMonitor();
    try {
      const update = await api('/preview-settings/clear-cache', { body: profile.key });
      applyMonitor(update);
      invalidatePreviews();
      confirmClear = null;
      notice = profile.queued;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
      scheduleMonitor();
    }
  }
</script>

<section class="preview-section" aria-labelledby="preview-settings-title">
  <h3 id="preview-settings-title">{text.previewSettings}</h3>
  {#if previews}
    <form class="preview-settings" onsubmit={savePreviews} oninput={() => (notice = '')}>
      <div class="preview-cards">
        {#each previewProfiles as profile (profile.key)}
          {@const { key, label, icon: Icon, hint, bytes, formats } = profile}
          {@const locks = previews.overrides?.[key] ?? {}}
          {@const locked = locks.format === true || locks.quality === true}
          {@const stats = progressFor(key)}
          {@const percent = completionPercent(stats.generated, stats.total)}
          <fieldset class="preview-card" aria-labelledby={'profile-title-' + key} disabled={busy}>
            <header class="preview-card-header">
              <span class="preview-card-icon"><Icon size={18} aria-hidden="true" /></span>
              <div>
                <h4 id={'profile-title-' + key}>{label}</h4>
                <p>{hint}</p>
              </div>
            </header>
            {#if locked}
              <p class="preview-env-note" role="note">{overrideHint(key, locks)}</p>
            {/if}
            <div class="preview-fields" class:locked>
              <label>
                {text.previewFormat}
                <select bind:value={previews[key].format} disabled={busy || locks.format === true}>
                  {#each formats as format (format)}
                    <option value={format}>{formatLabels[format]}</option>
                  {/each}
                </select>
              </label>
              <label>
                {text.previewQuality}
                <input
                  type="number"
                  min="1"
                  max="100"
                  required
                  bind:value={previews[key].quality}
                  disabled={busy || locks.quality === true}
                />
              </label>
            </div>
            <div class="preview-progress">
              <div
                class="progress-track"
                role="progressbar"
                aria-label={label}
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow={Math.round(percent * 10) / 10}
              >
                <span class="progress-fill" style="width: {percent}%"></span>
              </div>
              <p class="progress-summary">
                {text.previewProgressSummary
                  .replace('{generated}', formatCount(stats.generated))
                  .replace('{total}', formatCount(stats.total))
                  .replace('{percent}', percent.toFixed(1))}
              </p>
              <p class="progress-detail">
                <span>{text.previewMissing.replace('{count}', formatCount(stats.missing))}</span>
                {#if stats.queued > 0}
                  <span>· {text.previewQueued.replace('{count}', formatCount(stats.queued))}</span>
                {/if}
                {#if stats.failed > 0}
                  <span>· {text.previewFailed.replace('{count}', formatCount(stats.failed))}</span>
                {/if}
              </p>
            </div>
            <div class="preview-card-footer">
              <span class="cache-usage">{text.cacheUsage.replace('{size}', formatStorage(previews[bytes]))}</span>
              <button
                type="button"
                class="secondary clear-cache"
                aria-expanded={confirmClear === key}
                onclick={() => {
                  notice = '';
                  confirmClear = confirmClear === key ? null : key;
                }}
              >
                <Trash2 size={14} aria-hidden="true" />{profile.clear}
              </button>
            </div>
            {#if confirmClear === key}
              <div class="clear-confirmation">
                <p>{profile.warning}</p>
                <div class="clear-actions">
                  <button type="button" class="secondary" onclick={() => (confirmClear = null)}>
                    {text.cancel}
                  </button>
                  <button type="button" class="secondary rebuild-submit" onclick={() => clearCache(profile)}>
                    {text.confirmClearCache}
                  </button>
                </div>
              </div>
            {/if}
          </fieldset>
        {/each}
      </div>
      <div class="preview-settings-actions">
        {#if notice}<span class="preview-notice" role="status">
            <Check size={16} aria-hidden="true" />{notice}
          </span>{/if}
        <button type="button" class="secondary" disabled={busy || allLocked} onclick={resetPreviews}>
          {text.resetPreviewSettings}
        </button>
        <button type="submit" class="primary" disabled={busy}>{text.savePreviewSettings}</button>
      </div>
    </form>
  {:else if !error}
    <p>{text.loading}</p>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
  .preview-section {
    margin-top: 24px;
  }
  .preview-section > h3 {
    margin-bottom: 10px;
    font-size: 15px;
  }
  .preview-settings {
    display: grid;
    gap: 14px;
  }
  .preview-cards {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 260px), 1fr));
    gap: 12px;
  }
  .preview-card {
    min-width: 0;
    margin: 0;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .preview-card-header {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }
  .preview-card-icon {
    display: grid;
    place-items: center;
    flex: 0 0 34px;
    height: 34px;
    border-radius: 8px;
    color: var(--accent-ink);
    background: var(--accent-soft);
  }
  .preview-card-header h4 {
    margin: 0 0 3px;
    font-size: 14px;
    font-weight: 700;
  }
  .preview-card-header p {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .preview-fields {
    display: grid;
    grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr);
    gap: 10px;
    margin: 14px 0;
  }
  .preview-env-note {
    margin: 8px 0 0;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .preview-fields.locked {
    opacity: 0.55;
  }
  .preview-fields label {
    display: grid;
    gap: 5px;
    font-size: 12px;
    font-weight: 650;
  }
  .preview-fields select,
  .preview-fields input {
    width: 100%;
    min-width: 0;
    min-height: 38px;
    padding: 7px 9px;
    color: var(--ink);
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: 8px;
    font-size: 14px;
    font-weight: 500;
  }
  .preview-fields select:disabled,
  .preview-fields input:disabled {
    color: var(--muted);
    background: var(--surface-2);
    cursor: not-allowed;
  }
  .preview-progress {
    margin: 0 0 12px;
    padding: 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    font-variant-numeric: tabular-nums;
  }
  .progress-track {
    height: 7px;
    margin-bottom: 8px;
    overflow: hidden;
    border-radius: 999px;
    background: var(--line);
  }
  .progress-fill {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent-ink);
    transition: width 0.25s ease;
  }
  .progress-summary {
    margin: 0;
    color: var(--ink);
    font-size: 12px;
    font-weight: 600;
    line-height: 1.4;
  }
  .progress-detail {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin: 3px 0 0;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .preview-card-footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 7px;
    padding-top: 11px;
    border-top: 1px solid var(--line);
  }
  .cache-usage {
    color: var(--muted);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .clear-cache,
  .clear-actions button {
    min-height: 33px;
    padding: 6px 9px;
    font-size: 12px;
  }
  .clear-confirmation {
    display: grid;
    gap: 9px;
    margin-top: 10px;
    padding: 10px;
    border-radius: 8px;
    background: var(--error-bg);
    color: var(--error-ink);
    font-size: 12px;
    line-height: 1.5;
  }
  .clear-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    justify-content: flex-end;
  }
  .clear-actions button:not(.rebuild-submit) {
    color: var(--ink);
  }
  .preview-settings-actions {
    position: sticky;
    bottom: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 8px 14px;
    padding: 10px 0 2px;
    background: var(--surface);
  }
  .preview-notice {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--accent-ink);
    font-size: 13px;
  }
</style>
