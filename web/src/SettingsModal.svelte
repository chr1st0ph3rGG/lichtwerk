<script>
  import { onMount } from 'svelte';
  import { Moon, Sun, X } from 'lucide-svelte';
  import { text } from './i18n.js';
  import PerformanceDiagnostics from './PerformanceDiagnostics.svelte';
  import { ACCENTS, MODES, saveTheme, storedTheme } from './theme.js';

  let { onclose } = $props();
  let dialog = $state();
  let mode = $state(storedTheme().mode);
  let accent = $state(storedTheme().accent);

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
  });

  function pickMode(value) {
    mode = value;
    saveTheme({ mode: value });
  }

  function pickAccent(value) {
    accent = value;
    saveTheme({ accent: value });
  }
</script>

<dialog class="settings-dialog" bind:this={dialog} {onclose} aria-labelledby="settings-title">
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
  </div>
</dialog>

<style>
  .appearance-settings {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 16px 24px;
  }
  .appearance-settings .label-section {
    margin: 0;
  }
  @media (max-width: 540px) {
    .appearance-settings {
      grid-template-columns: 1fr;
      gap: 12px;
    }
  }
</style>
