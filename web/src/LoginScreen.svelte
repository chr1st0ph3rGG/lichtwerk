<script>
  import { api, session } from './api.svelte.js';
  import { text } from './i18n.js';
  import BrandMark from './BrandMark.svelte';

  let { sessionError = '' } = $props();
  let password = $state('');
  let loginError = $state('');
  let loginBusy = $state(false);
  const shownError = $derived(loginError || sessionError);

  async function login(event) {
    event.preventDefault();
    loginError = '';
    loginBusy = true;
    try {
      const result = await api('/login', { body: { password } });
      session.required = result.auth_required !== false;
      password = '';
      session.status = 'active';
    } catch (cause) {
      loginError = cause.message;
    } finally {
      loginBusy = false;
    }
  }
</script>

<main class="login-layout">
  <form class="login-card" onsubmit={login}>
    <BrandMark size={50} />
    <h1>lichtwerk</h1>
    <p>{text.loginHelp}</p>
    <label for="password">{text.password}</label>
    <input id="password" type="password" autocomplete="current-password" required bind:value={password} />
    {#if shownError}<p class="error" role="alert">{shownError}</p>{/if}
    <button class="primary" disabled={loginBusy}>{loginBusy ? text.signingIn : text.signIn}</button>
  </form>
</main>
