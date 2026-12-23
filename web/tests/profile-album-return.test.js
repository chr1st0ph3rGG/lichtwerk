import { render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { resetDirectories } from '../src/directoryState.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const person = { id: 11, name: 'Person B', namespace: 'person', album_count: 2, video_count: 0, image_count: 4 };
const trip = { id: 3, name: 'Trip', namespace: 'album', media_count: 2 };
const autumn = { id: 4, name: 'Autumn', namespace: 'album', media_count: 1 };

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => {
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockProfile() {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      const { pathname, searchParams } = new URL(path, 'http://localhost');
      requests.push({ pathname, searchParams });
      switch (pathname) {
        case '/api/session':
          return Response.json({ authenticated: true, auth_required: true });
        case '/api/options':
          return Response.json({ people: [person], tags: [], albums: [trip, autumn] });
        case '/api/status':
          return Response.json({ state: 'done', setup_complete: true, source_online: true });
        case '/api/tags/11':
          return Response.json({ ...person, manual_order: false });
        case '/api/tags/3':
          return Response.json({ ...trip, description: null, source_path: null, manual_order: false });
        case '/api/tags/4':
          return Response.json({ ...autumn, description: null, source_path: null, manual_order: false });
        case '/api/albums/3':
          return Response.json({
            id: 3,
            name: 'Trip',
            namespace: 'album',
            description: null,
            source_path: null,
            manual_order: false,
            media_count: 2,
            site_ids: []
          });
        case '/api/albums/4':
          return Response.json({
            id: 4,
            name: 'Autumn',
            namespace: 'album',
            description: null,
            source_path: null,
            manual_order: false,
            media_count: 1,
            site_ids: []
          });
        case '/api/albums':
          if (searchParams.get('q')) return Response.json({ items: [trip], next: null });
          if (searchParams.get('cursor') === 'c1') return Response.json({ items: [autumn], next: null });
          return Response.json({ items: [trip], next: 'c1' });
        case '/api/media':
          return Response.json({ items: [], next: null });
        default:
          if (/^\/api\/albums\/\d+\/previews$/.test(pathname)) return Response.json({ queued: 0 });
          if (/^\/api\/albums\/\d+\/tags$/.test(pathname)) return Response.json([]);
          throw Error(`Unexpected request ${path}`);
      }
    })
  );
  return requests;
}

const button = (name) => screen.getByRole('button', { name, exact: true });
const albumFetchCount = (requests) => requests.filter((entry) => entry.pathname === '/api/albums').length;

test('restores the profile albums, loaded pages, and scroll position after browser back', async () => {
  const requests = mockProfile();
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo');
  navigate('/people/11', { replace: true });
  render(App);

  const tripCard = await screen.findByRole('button', { name: 'Open Trip', exact: true });
  await user.click(button('Load more'));
  await screen.findByRole('button', { name: 'Open Autumn', exact: true });
  const albumRequests = albumFetchCount(requests);

  Object.defineProperty(window, 'scrollY', { value: 380, configurable: true });
  await user.click(tripCard);
  await screen.findByRole('heading', { name: 'Trip', exact: true });
  expect(location.pathname).toBe('/albums/3');

  scrollTo.mockClear();
  history.back();
  await screen.findByRole('heading', { name: 'Person B', exact: true });

  expect(screen.getByRole('button', { name: 'Open Trip', exact: true })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Open Autumn', exact: true })).toBeTruthy();
  expect(albumFetchCount(requests)).toBe(albumRequests);
  await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 380));
});

test('restores the profile search filter when returning from an album', async () => {
  mockProfile();
  const user = userEvent.setup();
  navigate('/people/11', { replace: true });
  render(App);

  const search = await screen.findByRole('searchbox', { name: 'Search albums' });
  await screen.findByRole('button', { name: 'Open Trip', exact: true });
  await user.type(search, 'Trip');
  await waitFor(() => expect(location.search).toBe('?q=Trip'));
  await user.click(await screen.findByRole('button', { name: 'Open Trip', exact: true }));
  await screen.findByRole('heading', { name: 'Trip', exact: true });

  history.back();
  await screen.findByRole('heading', { name: 'Person B', exact: true });

  expect(location.pathname).toBe('/people/11');
  expect(location.search).toBe('?q=Trip');
  expect(screen.getByRole('searchbox', { name: 'Search albums' }).value).toBe('Trip');
  expect(screen.getByRole('button', { name: 'Open Trip', exact: true })).toBeTruthy();
});

test('replaces a legacy person-scoped album URL with the canonical standalone route', async () => {
  const requests = mockProfile();
  navigate('/people/11/albums/3', { replace: true });
  render(App);

  expect(await screen.findByRole('heading', { name: 'Trip', exact: true })).toBeTruthy();
  expect(location.pathname).toBe('/albums/3');
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(true);
});
