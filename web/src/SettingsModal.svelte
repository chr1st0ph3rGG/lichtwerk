<script>
  import { onMount } from 'svelte';
  import { Moon, Sun, X } from 'lucide-svelte';
  import { api } from './api.svelte.js';
  import { text } from './i18n.js';
  import { ACCENTS, MODES, saveTheme, storedTheme } from './theme.js';

  let { onclose } = $props();
  let dialog = $state();
  let mode = $state(storedTheme().mode);
  let accent = $state(storedTheme().accent);
  let previews = $state(null);
  let busy = $state(false);
  let error = $state('');
  let saved = $state(false);
  const previewProfiles = [
    { key: 'grid', label: text.gridThumbnails, formats: ['webp', 'avif', 'jpeg'] },
    { key: 'large', label: text.largePreviews, formats: ['webp', 'avif'] },
  ];
  const formatLabels = { webp: 'WebP', avif: 'AVIF', jpeg: 'JPEG' };

  const modeLabels = { light: text.modeLight, dark: text.modeDark };
  const modeIcons = { light: Sun, dark: Moon };
  const accentLabels = {
    green: text.accentGreen,
    red: text.accentRed,
    blue: text.accentBlue,
    gray: text.accentGray,
    orange: text.accentOrange,
  };

  onMount(() => {
    dialog.showModal();
    const request = new AbortController();
    api('/preview-settings', { signal: request.signal })
      .then(settings => previews = settings)
      .catch(cause => {
        if (!request.signal.aborted) error = cause.message;
      });
    return () => request.abort();
  });

  function storageSize(bytes) {
    const [unit, scale] = bytes >= 1e9 ? ['gigabyte', 1e9]
      : bytes >= 1e6 ? ['megabyte', 1e6]
      : bytes >= 1e3 ? ['kilobyte', 1e3] : ['byte', 1];
    return new Intl.NumberFormat(undefined, { style: 'unit', unit, maximumFractionDigits: 1 })
      .format(bytes / scale);
  }

  async function savePreviews(event) {
    event.preventDefault();
    busy = true;
    saved = false;
    error = '';
    try {
      const { grid, large } = previews;
      previews = await api('/preview-settings', { body: { grid, large } });
      saved = true;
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

<dialog class="settings-dialog" bind:this={dialog} onclose={onclose} aria-labelledby="settings-title">
  <div class="dialog-panel">
    <div class="dialog-heading">
      <h2 id="settings-title">{text.settings}</h2>
      <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
    </div>
    <section class="label-section" aria-label={text.colorMode}>
      <h3>{text.colorMode}</h3>
      <div class="tabs" role="group" aria-label={text.colorMode}>
        {#each MODES as option (option.id)}
          {@const Icon = modeIcons[option.id]}
          <button class:active={mode === option.id} aria-pressed={mode === option.id} onclick={() => pickMode(option.id)}>
            <Icon size={15} strokeWidth={1.75} />{modeLabels[option.id]}
          </button>
        {/each}
      </div>
    </section>
    <section class="label-section" aria-label={text.accentColor}>
      <h3>{text.accentColor}</h3>
      <div class="swatches" role="group" aria-label={text.accentColor}>
        {#each ACCENTS as option (option.id)}
          <button class="swatch" aria-pressed={accent === option.id} style="--swatch: {option.sample}" onclick={() => pickAccent(option.id)}>
            <span class="swatch-dot" aria-hidden="true"></span>{accentLabels[option.id]}
          </button>
        {/each}
      </div>
    </section>
    <section class="label-section" aria-labelledby="preview-settings-title">
      <h3 id="preview-settings-title">{text.previewSettings}</h3>
      {#if previews}
        <form class="preview-settings" onsubmit={savePreviews} oninput={() => saved = false}>
          {#each previewProfiles as { key, label, formats } (key)}
            <fieldset disabled={busy}>
              <legend>{label}</legend>
              <label>
                {text.previewFormat}
                <select bind:value={previews[key].format}>
                  {#each formats as format (format)}
                    <option value={format}>{formatLabels[format]}</option>
                  {/each}
                </select>
              </label>
              <label>
                {text.previewQuality}
                <input type="number" min="1" max="100" required bind:value={previews[key].quality} />
              </label>
              <p>{key === 'grid'
                ? text.gridStorage.replace('{size}', storageSize(previews.persistent_bytes))
                : text.largeCache}</p>
            </fieldset>
          {/each}
          <div class="preview-settings-actions">
            <button type="submit" class="primary" disabled={busy}>{text.savePreviewSettings}</button>
            {#if saved}<span role="status">{text.previewSettingsSaved}</span>{/if}
          </div>
        </form>
      {:else if !error}
        <p>{text.loading}</p>
      {/if}
      {#if error}<p role="alert">{error}</p>{/if}
    </section>
  </div>
</dialog>

<style>
  .preview-settings { display: grid; gap: 12px; }
  fieldset {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 8px 12px;
    min-width: 0;
  }
  legend { font-weight: 600; }
  label { display: grid; gap: 4px; }
  fieldset p { grid-column: 1 / -1; margin: 0; }
  .preview-settings-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
</style>
