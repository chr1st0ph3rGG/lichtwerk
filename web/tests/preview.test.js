import { render, waitFor } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import Preview from '../src/Preview.svelte';
import { invalidatePreviews } from '../src/previewCache.svelte.js';

function setup(...responses) {
  let observe;
  const disconnect = vi.fn();
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback) {
        observe = (isIntersecting) => callback([{ isIntersecting }]);
      }
      observe() {}
      disconnect() {
        disconnect();
      }
    }
  );
  const fetch = vi.fn();
  for (const response of responses) fetch.mockResolvedValueOnce(response);
  vi.stubGlobal('fetch', fetch);
  const revoke = vi.fn();
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = vi.fn(() => 'blob:preview');
      static revokeObjectURL = revoke;
    }
  );
  return {
    ...render(Preview, { id: 8, version: 3, kind: 'video' }),
    fetch,
    enterViewport: () => observe(true),
    disconnect,
    revoke
  };
}

test('loads only on intersection and polls queued previews until the image is ready', async () => {
  const { container, fetch, enterViewport, unmount, revoke } = setup(
    new Response(null, { status: 202 }),
    new Response('preview', { status: 200 })
  );
  expect(fetch).not.toHaveBeenCalled();
  enterViewport();
  await waitFor(
    () => {
      expect(container.querySelector('img')?.getAttribute('src')).toBe('blob:preview');
    },
    { timeout: 5000 }
  );
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch).toHaveBeenLastCalledWith('/api/preview/8/3/grid', expect.anything());
  unmount();
  expect(revoke).toHaveBeenCalledWith('blob:preview');
});

test('keeps the placeholder on permanent failure', async () => {
  const { container, fetch, enterViewport } = setup(new Response(null, { status: 422 }));
  enterViewport();
  await waitFor(() => expect(fetch).toHaveBeenCalledOnce());
  expect(container.querySelector('img')).toBeNull();
  expect(container.querySelector('svg')).toBeTruthy();
});

test('disconnects and aborts an in-flight request on unmount', async () => {
  const { fetch, enterViewport, unmount, disconnect } = setup();
  fetch.mockReturnValue(new Promise(() => {}));
  enterViewport();
  await waitFor(() => expect(fetch).toHaveBeenCalledOnce());
  const { signal } = fetch.mock.calls[0][1];
  unmount();
  expect(signal.aborted).toBe(true);
  expect(disconnect).toHaveBeenCalledOnce();
});

test('reuses a loaded preview across remounts until invalidated', async () => {
  const first = setup(new Response('preview'), new Response('replacement'));
  first.enterViewport();
  await waitFor(() => expect(first.container.querySelector('img')).toBeTruthy());
  first.unmount();

  const second = render(Preview, { id: 8, version: 3, kind: 'video' });
  first.enterViewport();
  await waitFor(() => expect(second.container.querySelector('img')).toBeTruthy());
  expect(first.fetch).toHaveBeenCalledOnce();

  invalidatePreviews();
  await waitFor(() => expect(first.fetch).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(second.container.querySelector('img')).toBeTruthy());
});
