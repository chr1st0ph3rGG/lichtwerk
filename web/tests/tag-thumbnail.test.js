import { render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import TagThumbnail from '../src/TagThumbnail.svelte';

let intersect;
let createObjectURL;
let revokeObjectURL;

beforeEach(() => {
  intersect = null;
  createObjectURL = vi.fn(() => 'blob:cover');
  revokeObjectURL = vi.fn();
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback) {
        intersect = callback;
      }
      observe() {}
      disconnect() {}
    }
  );
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = createObjectURL;
      static revokeObjectURL = revokeObjectURL;
    }
  );
});

afterEach(() => {
  vi.useRealTimers();
});

test('requests site-scoped album covers', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response(null, { status: 202 }));
  vi.stubGlobal('fetch', fetch);
  const view = render(TagThumbnail, { props: { id: 5, revision: 2, site: 9 } });

  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch.mock.calls[0][0]).toBe('/api/tags/5/cover?site=9&revision=2');
  view.unmount();
});

test('polls the cover after intersection and revokes the object URL on unmount', async () => {
  vi.useFakeTimers();
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(new Response(null, { status: 202 }))
    .mockResolvedValue(new Response('image', { status: 200, headers: { 'Content-Type': 'image/jpeg' } }));
  vi.stubGlobal('fetch', fetch);
  const { container, unmount } = render(TagThumbnail, { props: { id: 5, revision: 2, initials: 'AB' } });

  expect(fetch).not.toHaveBeenCalled();
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch.mock.calls[0][0]).toBe('/api/tags/5/cover?revision=2');
  expect(container.querySelector('img')).toBeNull();
  expect(container.querySelector('strong').textContent).toBe('AB');

  await vi.advanceTimersByTimeAsync(1000);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(container.querySelector('img').getAttribute('src')).toBe('blob:cover');
  expect(createObjectURL).toHaveBeenCalledOnce();
  const signal = fetch.mock.calls[1][1].signal;
  unmount();
  expect(signal.aborted).toBe(true);
  expect(revokeObjectURL).toHaveBeenCalledWith('blob:cover');
});

test('keeps placeholders for non-image responses, failures, and missing ids', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response('<html>', { status: 200, headers: { 'Content-Type': 'text/html' } }));
  vi.stubGlobal('fetch', fetch);
  const initial = render(TagThumbnail, { props: { id: 5, initials: 'AB' } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(initial.container.querySelector('img')).toBeNull();
  expect(initial.container.querySelector('strong').textContent).toBe('AB');
  initial.unmount();

  fetch.mockImplementation(async () => {
    throw Error('offline');
  });
  const failing = render(TagThumbnail, { props: { id: 6 } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(failing.container.querySelector('img')).toBeNull();
  expect(failing.container.querySelector('svg')).toBeTruthy();
  failing.unmount();

  fetch.mockClear();
  const missing = render(TagThumbnail, { props: { id: 0 } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).not.toHaveBeenCalled();
  expect(missing.container.querySelector('svg')).toBeTruthy();
});

test('clears the retry timer on unmount while polling', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response(null, { status: 202 }));
  vi.stubGlobal('fetch', fetch);
  const view = render(TagThumbnail, { props: { id: 5 } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  const signal = fetch.mock.calls[0][1].signal;

  view.unmount();
  expect(signal.aborted).toBe(true);
  await vi.advanceTimersByTimeAsync(10000);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(createObjectURL).not.toHaveBeenCalled();
});

test('does not create an object URL when the response arrives after unmount', async () => {
  vi.useFakeTimers();
  let resolveFetch;
  const fetch = vi.fn(() => new Promise((resolve) => (resolveFetch = resolve)));
  vi.stubGlobal('fetch', fetch);
  const view = render(TagThumbnail, { props: { id: 5 } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  const signal = fetch.mock.calls[0][1].signal;

  view.unmount();
  expect(signal.aborted).toBe(true);
  resolveFetch(new Response('image', { status: 200, headers: { 'Content-Type': 'image/jpeg' } }));
  await vi.advanceTimersByTimeAsync(0);
  expect(createObjectURL).not.toHaveBeenCalled();
});

test('keeps loaded covers when scrolling out of view and reuses them after remount', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response('image', { headers: { 'Content-Type': 'image/jpeg' } }));
  vi.stubGlobal('fetch', fetch);
  const props = { id: 21, revision: 1, site: 2 };
  const first = render(TagThumbnail, { props });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(first.container.querySelector('img')).toBeTruthy();

  intersect([{ isIntersecting: false }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(first.container.querySelector('img')).toBeTruthy();
  expect(revokeObjectURL).not.toHaveBeenCalled();
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledOnce();
  first.unmount();

  const second = render(TagThumbnail, { props });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(second.container.querySelector('img')).toBeTruthy();
  expect(fetch).toHaveBeenCalledOnce();
  second.unmount();

  const changed = render(TagThumbnail, { props: { ...props, revision: 2 } });
  intersect([{ isIntersecting: true }]);
  await vi.advanceTimersByTimeAsync(0);
  expect(changed.container.querySelector('img')).toBeTruthy();
  expect(fetch).toHaveBeenCalledTimes(2);
});
