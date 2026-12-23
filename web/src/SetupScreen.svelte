<script>
  import { session } from './api.svelte.js';
  import { text } from './i18n.js';
  import BrandMark from './BrandMark.svelte';

  let { monitor, error, onlogout } = $props();
  const scan = $derived(monitor.status);
  const authRequired = $derived(session.required);
</script>

<main class="login-layout">
  <section class="login-card" aria-labelledby="setup-title">
    <BrandMark size={50} />
    <h1 id="setup-title">{scan ? text.initialSetup : text.loadingApp}</h1>
    {#if scan}
      <p>{text.setupHelp}</p>
      <p role="status">{scan.source_online ? text.sourceAvailable : text.setupSourceHelp}</p>
      <button class="primary" disabled={monitor.busy || !scan.source_online} onclick={monitor.setup}>
        {monitor.busy ? text.loading : text.completeSetup}
      </button>
    {:else}
      <p role="status">{text.checkStatus}</p>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if authRequired}<button class="secondary" onclick={onlogout}>{text.signOut}</button>{/if}
  </section>
</main>
