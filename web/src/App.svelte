<script>
  import { text } from './i18n.js';
  import { onMount, untrack } from 'svelte';
  import { invalidatePreviews } from './previewCache.svelte.js';
  import { api, session } from './api.svelte.js';
  import { resetDirectories } from './directoryState.svelte.js';
  import { createScanMonitor } from './scan.svelte.js';
  import { route } from './router.svelte.js';
  import { tagStore, refreshOptions, bumpCover, startTagStore } from './tagStore.svelte.js';
  import BrandMark from './BrandMark.svelte';
  import LoginScreen from './LoginScreen.svelte';
  import SetupScreen from './SetupScreen.svelte';
  import LibraryScreen from './LibraryScreen.svelte';

  const auth = $derived(session.status);
  let loginError = $state('');
  let error = $state('');
  let scanRevision = $state(0);
  let rebuildRevision = $state(0);
  const setError = (message) => (error = message);
  const monitor = createScanMonitor({
    enabled: () => auth === 'active',
    showFailures: () => route.page === 'import',
    onComplete: (previous, current) => {
      scanRevision += 1;
      bumpCover();
      invalidatePreviews();
      if (current.rebuild) {
        tagStore.known = {};
        resetDirectories();
        rebuildRevision += 1;
      }
      refreshOptions().catch((cause) => setError(cause.message));
    },
    setError
  });
  const scan = $derived(monitor.status);
  const setupComplete = $derived(scan?.setup_complete === true);
  startTagStore(setError);

  $effect(() => {
    if (auth !== 'active') untrack(invalidatePreviews);
  });

  onMount(() => {
    api('/session')
      .then((result) => {
        session.required = result.auth_required !== false;
        session.status = 'active';
      })
      .catch((cause) => {
        if (session.status === 'loading') {
          session.status = 'signed-out';
          loginError = cause.message;
        }
      });
  });

  async function logout() {
    try {
      await api('/logout', { body: {} });
      session.status = 'signed-out';
    } catch (cause) {
      error = cause.message;
    }
  }
</script>

{#if auth === 'loading'}
  <div class="splash"><BrandMark size={46} /><span>{text.loadingApp}</span></div>
{:else if auth !== 'active'}
  <LoginScreen sessionError={loginError} />
{:else if !setupComplete}
  <SetupScreen {monitor} {error} onlogout={logout} />
{:else}
  <LibraryScreen {monitor} {scanRevision} {rebuildRevision} {error} {setError} onlogout={logout} />
{/if}
