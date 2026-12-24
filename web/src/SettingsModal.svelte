<script>
  import { onMount } from 'svelte';
  import { Check, Grid2X2, Image, Moon, Sun, Trash2, X } from 'lucide-svelte';
  import { api } from './api.svelte.js';
  import { invalidatePreviews } from './previewCache.svelte.js';
  import { text } from './i18n.js';
  import PerformanceDiagnostics from './PerformanceDiagnostics.svelte';
  import { ACCENTS, MODES, saveTheme, storedTheme } from './theme.js';

  let { onclose } = $props();
  let dialog = $state();
  let mode = $state(storedTheme().mode);
  let accent = $state(storedTheme().accent);
  let previews = $state(null);
  let busy = $state(false);
  let error = $state('');
  let notice = $state('');
  let confirmClear = $state(null);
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
    grid: { format: 'webp', quality: 80 },
    large: { format: 'webp', quality: 88 }
  };
  const previewEnvNames = {
    grid: { format: 'GALLERY_PREVIEW_GRID_FORMAT', quality: 'GALLERY_PREVIEW_GRID_QUALITY' },
    large: { format: 'GALLERY_PREVIEW_LARGE_FORMAT', quality: 'GALLERY_PREVIEW_LARGE_QUALITY' }
  };
  const allLocked = $derived(
    !!previews &&
      previewProfiles.every(({ key }) => ['format', 'quality'].every((field) => previews.overrides?.[key]?.[field]))
  );

  const modeLabels = { light: text.modeLight, dark: text.modeDark };
  const modeIcons = { light: Sun, dark: Moon };
  const accentLabels = {
    green: text.accentGreen,
    red: text.accentRed,
    blue: text.accentBlue,
    gray: text.accentGray,
    orange: text.accentOrange
  };

  onMount(() => {
    dialog.showModal();
    const request = new AbortController();
    api('/preview-settings', { signal: request.signal })
      .then((settings) => (previews = settings))
      .catch((cause) => {
        if (!request.signal.aborted) error = cause.message;
      });
    return () => request.abort();
  });

  function storageSize(bytes) {
    if (bytes < 1e3) return new Intl.NumberFormat().format(bytes) + ' B';
    const [unit, scale] = bytes >= 1e9 ? ['gigabyte', 1e9] : bytes >= 1e6 ? ['megabyte', 1e6] : ['kilobyte', 1e3];
    return new Intl.NumberFormat(undefined, { style: 'unit', unit, maximumFractionDigits: 1 }).format(bytes / scale);
  }

  async function savePreviews(event) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    notice = '';
    error = '';
    try {
      const { grid, large } = previews;
      previews = await api('/preview-settings', { body: { grid, large } });
      invalidatePreviews();
      confirmClear = null;
      notice = text.previewSettingsSaved;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
    }
  }

  async function resetPreviews() {
    if (busy) return;
    busy = true;
    notice = '';
    error = '';
    try {
      const defaults = previews.defaults ?? defaultPreviews;
      previews = await api('/preview-settings', {
        body: { grid: defaults.grid, large: defaults.large }
      });
      invalidatePreviews();
      confirmClear = null;
      notice = text.previewSettingsReset;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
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
    try {
      const { persistent_bytes, large_bytes } = await api('/preview-settings/clear-cache', { body: profile.key });
      previews.persistent_bytes = persistent_bytes;
      previews.large_bytes = large_bytes;
      invalidatePreviews();
      confirmClear = null;
      notice = profile.queued;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
    }
  }

  function pickMode(value) {
    mode = value;
    saveTheme({ mode: value });
  }

  function pickAccent(value) {
    accent = value;
    saveTheme({ accent: value });
  }
</script>

<dialog class="settings-dialog preview-dialog" bind:this={dialog} {onclose} aria-labelledby="settings-title">
  <div class="dialog-panel">
    <div class="dialog-heading">
      <h2 id="settings-title">{text.settings}</h2>
      <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
    </div>
    <div class="appearance-settings">
      <section class="label-section" aria-label={text.colorMode}>
        <h3>{text.colorMode}</h3>
        <div class="tabs" role="group" aria-label={text.colorMode}>
          {#each MODES as option (option.id)}
            {@const Icon = modeIcons[option.id]}
            <button
              class:active={mode === option.id}
              aria-pressed={mode === option.id}
              onclick={() => pickMode(option.id)}
            >
              <Icon size={15} strokeWidth={1.75} />{modeLabels[option.id]}
            </button>
          {/each}
        </div>
      </section>
      <section class="label-section" aria-label={text.accentColor}>
        <h3>{text.accentColor}</h3>
        <div class="swatches" role="group" aria-label={text.accentColor}>
          {#each ACCENTS as option (option.id)}
            <button
              class="swatch"
              aria-pressed={accent === option.id}
              style="--swatch: {option.sample}"
              onclick={() => pickAccent(option.id)}
            >
              <span class="swatch-dot" aria-hidden="true"></span>{accentLabels[option.id]}
            </button>
          {/each}
        </div>
      </section>
    </div>
    <PerformanceDiagnostics />
    <section class="preview-section" aria-labelledby="preview-settings-title">
      <h3 id="preview-settings-title">{text.previewSettings}</h3>
      {#if previews}
        <form class="preview-settings" onsubmit={savePreviews} oninput={() => (notice = '')}>
          <div class="preview-cards">
            {#each previewProfiles as profile (profile.key)}
              {@const { key, label, icon: Icon, hint, bytes, formats } = profile}
              {@const locks = previews.overrides?.[key] ?? {}}
              {@const locked = locks.format === true || locks.quality === true}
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
                <div class="preview-card-footer">
                  <span class="cache-usage">{text.cacheUsage.replace('{size}', storageSize(previews[bytes]))}</span>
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
  </div>
</dialog>

<style>
  dialog.preview-dialog {
    max-width: 700px;
  }
  .preview-dialog .dialog-panel {
    padding: clamp(16px, 4vw, 26px);
  }
  .preview-dialog .dialog-heading h2 {
    font-size: 20px;
  }
  .appearance-settings {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 16px 24px;
  }
  .appearance-settings .label-section {
    margin: 0;
  }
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
  @media (max-width: 540px) {
    .appearance-settings {
      grid-template-columns: 1fr;
      gap: 12px;
    }
  }
</style>
