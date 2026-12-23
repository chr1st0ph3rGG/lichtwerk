// @ts-check
import { text } from './i18n.js';
import { diagnosticRoute, recordTiming } from './performance.js';

/**
 * @typedef {{setup_complete: boolean, source_online: boolean} & (
 *   {state: 'idle', id?: never, skipped?: SkippedEntry[]} |
 *   {state: 'queued' | 'running' | 'done' | 'failed', id: number, files: number, directories: number, error: string | null, skipped: SkippedEntry[], rebuild?: boolean}
 * )} ScanStatus
 * @typedef {{path: string, error: string}} SkippedEntry
 * @typedef {[name: string, variant: string, error: string | null]} PreviewFailure
 * @typedef {{
 *   '/status': ScanStatus,
 *   '/failures': PreviewFailure[],
 *   '/scan': {id: number},
 *   '/scan/rebuild': {id: number},
 *   '/setup': {setup_complete: boolean},
 *   '/retry-previews': {queued: number}
 * }} ScanResponses
 */

// Shared session state. Every caller of api() observes a rejected session,
// so components no longer need the App to pass its request helper down.
export const session = $state({ status: 'loading', required: true });

/**
 * @template {string} Path
 * @param {Path} path
 * @param {{body?: unknown, signal?: AbortSignal}} [options]
 * @returns {Promise<Path extends keyof ScanResponses ? ScanResponses[Path] : unknown>}
 */
export async function api(path, { body, signal } = {}) {
  const diagnostic = body === undefined ? diagnosticRoute(path) : null;
  const started = performance.now();
  /** @type {Response | undefined} */
  let response;
  try {
    response = await fetch(
      '/api' + path,
      body === undefined
        ? { signal }
        : {
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'X-Gallery-Request': '1' },
            body: JSON.stringify(body),
            signal
          }
    );
    if (!response.ok) {
      if (response.status === 401 && path !== '/login') session.status = 'signed-out';
      /** @type {{code?: keyof typeof text.errors, error?: string} | null} */
      const data = await response.json().catch(() => null);
      const message = data?.code ? text.errors[data.code] : undefined;
      throw Object.assign(new Error(message ?? data?.error ?? text.requestFailed), {
        status: response.status,
        code: data?.code
      });
    }
    return await response.json();
  } finally {
    if (diagnostic && !signal?.aborted) {
      recordTiming(
        diagnostic,
        performance.now() - started,
        response?.status ?? 0,
        response?.headers?.get('server-timing')
      );
    }
  }
}
