// @ts-check
import { untrack } from 'svelte';
import { api } from './api.svelte.js';

/** @typedef {import('./api.svelte.js').ScanStatus} ScanStatus */
/** @typedef {import('./api.svelte.js').PreviewFailure} PreviewFailure */

const pollInterval = 3500;
const maxIdleInterval = 30000;
/** @param {ScanStatus | null} status */
const isActive = (status) => status?.state === 'queued' || status?.state === 'running';

/**
 * @param {{
 *   enabled: () => boolean,
 *   showFailures: () => boolean,
 *   onComplete: (previous: ScanStatus, current: ScanStatus) => void,
 *   setError: (message: string) => void
 * }} callbacks
 */
export function createScanMonitor({ enabled, showFailures, onComplete, setError }) {
  /** @type {ScanStatus | null} */
  let status = $state(null);
  /** @type {PreviewFailure[]} */
  let failures = $state([]);
  let busy = $state(false);
  let idleInterval = pollInterval;
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let timer;
  /** @type {AbortController | undefined} */
  let request;
  /** @type {AbortController | undefined} */
  let sessionController;
  let wasShowingFailures = showFailures();

  function cancelPoll() {
    clearTimeout(timer);
    request?.abort();
  }

  async function refresh(reportError = true) {
    if (!sessionController || sessionController.signal.aborted) return;
    cancelPoll();
    if (reportError) idleInterval = pollInterval;
    const current = new AbortController();
    request = current;
    try {
      const result = await api('/status', { signal: current.signal });
      if (current.signal.aborted) return;
      const previous = status;
      status = result;
      // A scan started elsewhere can finish between two idle polls.
      if (result.state === 'done' && previous && (isActive(previous) || previous.id !== result.id))
        onComplete(previous, result);
      if (showFailures()) {
        const entries = await api('/failures', { signal: current.signal });
        if (!current.signal.aborted) failures = entries;
      }
    } catch (cause) {
      if (!current.signal.aborted && reportError) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (!current.signal.aborted) {
        const active = isActive(status);
        timer = setTimeout(() => refresh(false), active ? pollInterval : idleInterval);
        idleInterval = active ? pollInterval : Math.min(idleInterval * 2, maxIdleInterval);
      }
    }
  }

  $effect(() => {
    if (!enabled()) {
      status = null;
      failures = [];
      return;
    }
    const currentSession = new AbortController();
    sessionController = currentSession;
    untrack(refresh);
    return () => {
      currentSession.abort();
      cancelPoll();
      busy = false;
    };
  });

  $effect(() => {
    const showing = showFailures();
    if (showing && !wasShowingFailures) untrack(refresh);
    wasShowingFailures = showing;
  });

  /**
   * @param {'/setup' | '/scan' | '/scan/rebuild' | '/retry-previews'} path
   * @param {boolean} [block]
   * @param {{confirmed: boolean, confirmation: string}} [body]
   */
  async function action(path, block = true, body) {
    const signal = sessionController?.signal;
    if (!signal || signal.aborted || (block && busy)) return;
    if (block) {
      busy = true;
      setError('');
    }
    try {
      await api(path, { body: body ?? {}, signal });
      if (!signal.aborted) await refresh();
    } catch (cause) {
      if (!signal.aborted) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (block && !signal.aborted) busy = false;
    }
  }

  return {
    get status() {
      return status;
    },
    get failures() {
      return failures;
    },
    get busy() {
      return busy;
    },
    get active() {
      return isActive(status);
    },
    refresh,
    setup: () => action('/setup'),
    start: () => action('/scan'),
    /** @param {string} confirmation */
    rebuild: (confirmation) => action('/scan/rebuild', true, { confirmed: true, confirmation }),
    retry: () => action('/retry-previews', false)
  };
}
