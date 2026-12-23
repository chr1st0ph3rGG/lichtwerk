import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import VideoPreview from '../src/VideoPreview.svelte';

let observers;

beforeEach(() => {
  observers = [];
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback) {
        observers.push(callback);
      }
      observe() {}
      disconnect() {}
    }
  );
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = vi.fn(() => 'blob:video');
      static revokeObjectURL = vi.fn();
    }
  );
});

afterEach(() => {
  vi.useRealTimers();
});

function intersectAll() {
  for (const callback of [...observers]) callback([{ isIntersecting: true }]);
}

function pointer(type, pointerType) {
  const event = new Event(type);
  Object.defineProperty(event, 'pointerType', { value: pointerType });
  return event;
}

test('loads the first frame, polls hover frames, reports duration, and cycles frames', async () => {
  vi.useFakeTimers();
  const onduration = vi.fn();
  const fetch = vi.fn(async () => new Response('frame', { status: 200, headers: { 'X-Video-Duration': '75' } }));
  vi.stubGlobal('fetch', fetch);
  const { container } = render(VideoPreview, { props: { id: 4, version: 2, onduration } });

  expect(fetch).not.toHaveBeenCalled();
  intersectAll();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch.mock.calls[0][0]).toBe('/api/preview/4/2/video-start?duration=1');
  const startImage = container.querySelector('.video-frame img');
  expect(startImage).toBeTruthy();
  await fireEvent.load(startImage);
  expect(onduration).toHaveBeenCalledWith(75);

  const root = container.querySelector('.video-thumbnail');
  await fireEvent(root, pointer('pointerenter', 'touch'));
  expect(container.querySelectorAll('.video-frame')).toHaveLength(1);
  expect(fetch).toHaveBeenCalledTimes(1);

  await fireEvent(root, pointer('pointerenter', 'mouse'));
  expect(container.querySelectorAll('.video-frame')).toHaveLength(3);
  intersectAll();
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(3);
  const urls = fetch.mock.calls.map((call) => call[0]);
  expect(urls).toEqual([
    '/api/preview/4/2/video-start?duration=1',
    '/api/preview/4/2/video-middle',
    '/api/preview/4/2/video-end'
  ]);

  const images = [...container.querySelectorAll('.video-frame img')];
  expect(images).toHaveLength(3);
  for (const image of images) await fireEvent.load(image);
  await vi.advanceTimersByTimeAsync(0);
  const visible = () =>
    [...container.querySelectorAll('.video-frame')].map((frame) => frame.classList.contains('visible'));
  expect(visible()).toEqual([true, false, false]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(visible()).toEqual([false, true, false]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(visible()).toEqual([false, false, true]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(visible()).toEqual([true, false, false]);

  await fireEvent(root, pointer('pointerleave', 'mouse'));
  await vi.advanceTimersByTimeAsync(2000);
  expect(visible()).toEqual([true, false, false]);
});

test('ignores missing, invalid, and non-positive duration headers', async () => {
  vi.useFakeTimers();
  for (const [value, expected] of [
    [undefined, null],
    ['abc', null],
    ['0', null],
    ['90', 90]
  ]) {
    observers = [];
    const onduration = vi.fn();
    vi.stubGlobal(
      'fetch',
      vi.fn(
        async () =>
          new Response('frame', {
            status: 200,
            headers: value === undefined ? {} : { 'X-Video-Duration': value }
          })
      )
    );
    const { container, unmount } = render(VideoPreview, { props: { id: 1, version: 1, onduration } });
    intersectAll();
    await vi.advanceTimersByTimeAsync(0);
    const image = container.querySelector('.video-frame img');
    expect(image).toBeTruthy();
    await fireEvent.load(image);
    if (expected === null) expect(onduration).not.toHaveBeenCalled();
    else expect(onduration).toHaveBeenCalledWith(expected);
    unmount();
  }
});
