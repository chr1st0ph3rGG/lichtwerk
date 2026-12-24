import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import AlbumCard from '../src/AlbumCard.svelte';
import GalleryGrid from '../src/GalleryGrid.svelte';
import PhotoCard from '../src/PhotoCard.svelte';
import VideoCard from '../src/VideoCard.svelte';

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
      static createObjectURL = vi.fn(() => 'blob:card');
      static revokeObjectURL = vi.fn();
    }
  );
});

afterEach(() => {
  vi.useRealTimers();
});

function intersectAll() {
  for (const callback of observers) callback([{ isIntersecting: true }]);
}

test('photo cards show the shared card layout, a single photo icon, and no counter', async () => {
  const item = { id: 8, name: 'album.jpg', kind: 'image', version: 2 };
  const open = vi.fn();
  const select = vi.fn();
  const move = vi.fn();
  const view = render(PhotoCard, { props: { item, open } });

  let card = screen.getByRole('button', { name: 'Open album.jpg' });
  expect(within(card).getByText('album')).toBeTruthy();
  expect(card.querySelector('.card-image .image-icon svg.lucide-image')).toBeTruthy();
  expect(card.querySelector('.image-icon .icon-count')).toBeNull();
  expect(card.querySelector('.card-image .preview')).toBeTruthy();
  expect(card.getAttribute('aria-pressed')).toBeNull();
  await fireEvent.click(card);
  expect(open).toHaveBeenCalledWith(item);

  await view.rerender({ item, open, select, move, selected: false });
  card = screen.getByRole('button', { name: 'Select album.jpg' });
  expect(card.getAttribute('aria-pressed')).toBe('false');
  expect(card.classList.contains('media-selected')).toBe(false);
  await fireEvent.click(card, { shiftKey: true });
  expect(select).toHaveBeenCalledWith(item, true);

  await view.rerender({ item, open, select, move, selected: true, moving: true });
  expect(card.classList.contains('media-selected')).toBe(true);
  expect(card.querySelector('.media-selection-mark svg.lucide-check')).toBeTruthy();
  const earlier = screen.getByRole('button', { name: 'Move album.jpg earlier' });
  expect(earlier.disabled).toBe(true);
  await view.rerender({ item, open, select, move, selected: true, moving: false });
  await fireEvent.click(earlier);
  await fireEvent.click(screen.getByRole('button', { name: 'Move album.jpg later' }));
  expect(move.mock.calls).toEqual([
    [item, -1],
    [item, 1]
  ]);
});

test('album cards keep their site attribution and photo counter in the shared layout', async () => {
  const album = {
    id: 3,
    name: 'Studio',
    site_id: 5,
    site_name: 'Studio site',
    source_path: 'Person A/Studio',
    media_count: 4
  };
  const open = vi.fn();
  const view = render(AlbumCard, { props: { item: album, open, revision: 7 } });

  const card = screen.getByRole('button', { name: 'Open Studio · Studio site · Person A/Studio' });
  expect(card.querySelector('.card-image .image-icon svg.lucide-images')).toBeTruthy();
  expect(within(card).getByRole('img', { name: '4 photos' }).textContent.trim()).toBe('4');
  expect(card.querySelector('.site-name').textContent).toBe('Studio site');
  expect(card.querySelector('.site-name svg.lucide-globe')).toBeTruthy();
  expect(card.querySelector('strong').getAttribute('title')).toBe('Person A/Studio');
  expect(view.container.querySelector('.tag-thumbnail')).toBeTruthy();
  await fireEvent.click(card);
  expect(open).toHaveBeenCalledWith(album);

  await view.rerender({ item: album, open, select: vi.fn() });
  expect(screen.getByRole('button', { name: 'Select Studio · Studio site · Person A/Studio' })).toBeTruthy();
});

test('video cards show the duration badge once the first frame reports it', async () => {
  const video = { id: 4, name: 'clip.mp4', kind: 'video', version: 2 };
  const open = vi.fn();
  const onduration = vi.fn();
  const fetch = vi.fn(async () => new Response('frame', { status: 200, headers: { 'X-Video-Duration': '75' } }));
  vi.stubGlobal('fetch', fetch);
  const view = render(VideoCard, { props: { item: video, video, open, onduration } });

  let card = screen.getByRole('button', { name: 'Open clip.mp4' });
  expect(within(card).getByText('clip')).toBeTruthy();
  expect(card.querySelector('.image-icon svg.lucide-video')).toBeTruthy();
  expect(card.querySelector('.video-thumbnail')).toBeTruthy();
  await fireEvent.click(card);
  expect(open).toHaveBeenCalledWith(video);

  intersectAll();
  await waitFor(() => expect(onduration).toHaveBeenCalledWith(75));
  expect(fetch.mock.calls[0][0]).toBe('/api/preview/4/2/video-start?duration=1');

  await view.rerender({ item: video, video, open, onduration, duration: 75 });
  card = screen.getByRole('button', { name: 'Open clip.mp4' });
  const duration = within(card).getByRole('img', { name: 'Video duration 1:15' });
  expect(duration.textContent.trim()).toBe('1:15');
  expect(duration.querySelector('svg.lucide-circle-play')).toBeTruthy();
  expect(card.querySelector('.image-icon svg.lucide-video')).toBeNull();
});

test('GalleryGrid keeps the duration badge on video cards in the media view', async () => {
  const video = { id: 6, name: 'last.mp4', kind: 'video', version: 1 };
  const fetch = vi.fn(async () => new Response('frame', { status: 200, headers: { 'X-Video-Duration': '65' } }));
  vi.stubGlobal('fetch', fetch);
  render(GalleryGrid, { props: { items: [video], albumMode: false, open: vi.fn() } });

  const card = screen.getByRole('button', { name: 'Open last.mp4' });
  expect(card.querySelector('.image-icon svg.lucide-video')).toBeTruthy();
  intersectAll();
  const duration = await screen.findByRole('img', { name: 'Video duration 1:05' });
  expect(duration.textContent.trim()).toBe('1:05');
});
