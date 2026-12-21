import { text } from './i18n.js';

// Shared session state. Every caller of api() observes a rejected session,
// so components no longer need the App to pass its request helper down.
export const session = $state({ status: 'loading', required: true });

export async function api(path, { body, signal } = {}) {
  const response = await fetch('/api' + path, body === undefined ? { signal } : {
    method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Gallery-Request': '1' },
    body: JSON.stringify(body), signal,
  });
  if (!response.ok) {
    if (response.status === 401 && path !== '/login') session.status = 'signed-out';
    const data = await response.json().catch(() => null);
    throw Error(text.errors[data?.code] ?? data?.error ?? text.requestFailed);
  }
  return response.json();
}
