<script>
  import { onMount, tick } from 'svelte';
  import { text } from './i18n.js';

  let { onclose, onrebuild, disabled = false } = $props();
  let dialog = $state();
  let input = $state();
  let reviewing = $state(true);
  let confirmation = $state('');

  onMount(() => dialog.showModal());

  async function continueToConfirmation() {
    reviewing = false;
    await tick();
    input?.focus();
  }

  function submit(event) {
    event.preventDefault();
    if (reviewing || confirmation !== 'REBUILD' || disabled) return;
    onrebuild(confirmation);
    dialog.close();
  }
</script>

<dialog
  class="settings-dialog rebuild-dialog"
  bind:this={dialog}
  {onclose}
  aria-labelledby="rebuild-title"
  aria-describedby="rebuild-warning"
>
  <form class="dialog-panel" onsubmit={submit}>
    <div class="dialog-heading">
      <h2 id="rebuild-title">{text.rebuildCatalog}</h2>
    </div>
    <p id="rebuild-warning">{text.rebuildWarning}</p>
    {#if !reviewing}
      <label class="rebuild-confirmation">
        {text.rebuildConfirmation}
        <input bind:this={input} bind:value={confirmation} autocomplete="off" spellcheck="false" />
      </label>
    {/if}
    <div class="heading-actions">
      <button class="secondary" type="button" onclick={() => dialog.close()}>{text.cancel}</button>
      {#if reviewing}
        <button class="secondary" type="button" onclick={continueToConfirmation} {disabled}>
          {text.rebuildContinue}
        </button>
      {:else}
        <button class="secondary rebuild-submit" type="submit" disabled={disabled || confirmation !== 'REBUILD'}>
          {text.rebuildSubmit}
        </button>
      {/if}
    </div>
  </form>
</dialog>
