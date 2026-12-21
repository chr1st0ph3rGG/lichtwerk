import { untrack } from 'svelte';
import { api } from './api.svelte.js';

const pollInterval = 3500;
const maxIdleInterval = 30000;
const isActive = status => status?.state === 'queued' || status?.state === 'running';

export function createScanMonitor({ enabled, showFailures, onComplete, setError }) {
  let status = $state(null);
  let failures = $state([]);
  let busy = $state(false);
  let idleInterval = pollInterval;
  let timer;
  let request;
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
      if (result.state === 'done' && previous
        && (isActive(previous) || previous.id !== result.id)) onComplete(previous);
      if (showFailures()) {
        const entries = await api('/failures', { signal: current.signal });
        if (!current.signal.aborted) failures = entries;
      }
    } catch (cause) {
      if (!current.signal.aborted && reportError) setError(cause.message);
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

  async function action(path, block = true) {
    const signal = sessionController?.signal;
    if (!signal || signal.aborted || (block && busy)) return;
    if (block) {
      busy = true;
      setError('');
    }
    try {
      await api(path, { body: {}, signal });
      if (!signal.aborted) await refresh();
    } catch (cause) {
      if (!signal.aborted) setError(cause.message);
    } finally {
      if (block && !signal.aborted) busy = false;
    }
  }

  return {
    get status() { return status; },
    get failures() { return failures; },
    get busy() { return busy; },
    get active() { return isActive(status); },
    refresh,
    setup: () => action('/setup'),
    start: () => action('/scan'),
    retry: () => action('/retry-previews', false),
  };
}
