import { expect, test, vi } from 'vitest';
import { cachedPreview, invalidatePreviews, previewCache, rememberPreview } from '../src/previewCache.svelte.js';

const headers = new Headers({ 'cache-control': 'private, no-cache', 'x-video-duration': '12' });
const blob = new Blob(['preview']);

test('keeps bytes and headers, rejects stale generations and no-store images, and expires entries', () => {
  const now = vi.spyOn(Date, 'now').mockReturnValue(1000);
  const generation = previewCache.revision;
  rememberPreview('/one', blob, headers, generation);
  expect(cachedPreview('/one').blob).toBe(blob);
  expect(cachedPreview('/one').headers.get('x-video-duration')).toBe('12');
  rememberPreview('/stale', blob, new Headers({ 'cache-control': 'private, no-store' }), generation);
  expect(cachedPreview('/stale')).toBeUndefined();
  now.mockReturnValue(1000 + 5 * 60 * 1000);
  expect(cachedPreview('/one')).toBeUndefined();
  rememberPreview('/one', blob, headers, generation);
  invalidatePreviews();
  expect(cachedPreview('/one')).toBeUndefined();
  rememberPreview('/old', blob, headers, generation);
  expect(cachedPreview('/old')).toBeUndefined();
});

test('bounds memory and evicts the least recently used entry', () => {
  const generation = previewCache.revision;
  for (let i = 0; i < 512; i++) rememberPreview('/' + i, blob, headers, generation);
  expect(cachedPreview('/0')).toBeTruthy();
  rememberPreview('/512', blob, headers, generation);
  expect(cachedPreview('/1')).toBeUndefined();
  expect(cachedPreview('/0')).toBeTruthy();
  const huge = { size: 64 * 1024 * 1024 + 1 };
  rememberPreview('/huge', huge, headers, generation);
  expect(cachedPreview('/huge')).toBeUndefined();
  const large = { size: 40 * 1024 * 1024 };
  rememberPreview('/large', large, headers, generation);
  rememberPreview('/large', large, headers, generation);
  rememberPreview('/large-2', large, headers, generation);
  expect(cachedPreview('/large')).toBeUndefined();
  expect(cachedPreview('/large-2')).toBeTruthy();
});

test('does not retain posters whose requested duration is not available yet', () => {
  const generation = previewCache.revision;
  const url = '/video?duration=1';
  for (const value of ['', 'invalid', '0']) {
    rememberPreview(url, blob, new Headers({ 'x-video-duration': value }), generation);
    expect(cachedPreview(url)).toBeUndefined();
  }
  rememberPreview(url, blob, headers, generation);
  expect(cachedPreview(url).headers.get('x-video-duration')).toBe('12');
});
