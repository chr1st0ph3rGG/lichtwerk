import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { resetDirectories } from '../src/directoryState.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const siteA = {
  id: 5,
  name: 'Site A',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 1
};
const siteB = {
  id: 6,
  name: 'Site B',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 1
};
const person = {
  id: 11,
  name: 'Person B',
  namespace: 'person',
  album_count: 2,
  video_count: 0,
  image_count: 2
};
const albumA = {
  id: 3,
  name: 'Summer A',
  namespace: 'album',
  source_path: 'Site A/Summer',
  site_id: 5,
  site_name: 'Site A',
  media_count: 2,
  video: null
};
const albumB = {
  id: 4,
  name: 'Summer B',
  namespace: 'album',
  source_path: 'Site B/Summer',
  site_id: 6,
  site_name: 'Site B',
  media_count: 1,
  video: null
};
const details = {
  3: {
    id: 3,
    name: 'Summer A',
    namespace: 'album',
    description: 'Site A album',
    source_path: null,
    manual_order: false,
    media_count: 2,
    site_id: 5,
    site_name: 'Site A'
  },
  4: {
    id: 4,
    name: 'Summer B',
    namespace: 'album',
    description: 'Site B album',
    source_path: null,
    manual_order: false,
    media_count: 1,
    site_id: 6,
    site_name: 'Site B'
  }
};
const photoA = { id: 101, name: 'a.jpg', kind: 'image', version: 1, person_id: 11, album_id: 3 };
const photoA2 = { id: 102, name: 'a2.jpg', kind: 'image', version: 1, person_id: 11, album_id: 3 };
const photoB = { id: 201, name: 'b.jpg', kind: 'image', version: 1, person_id: 12, album_id: 4 };

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => {
  vi.useRealTimers();
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockApp({ albumDetail = details[3], overview = [albumA, albumB], personAlbums = [albumA, albumB] } = {}) {
  const requests = [];
  const fetch = vi.fn(async (path, init = {}) => {
    const url = new URL(path, 'http://localhost');
    const { pathname, searchParams } = url;
    requests.push({ pathname, searchParams, init });
    if (pathname === '/api/session') {
      return Response.json({ authenticated: true, auth_required: true });
    }
    if (pathname === '/api/options') {
      return Response.json({ people: [person], tags: [], albums: [] });
    }
    if (pathname === '/api/status') {
      return Response.json({ state: 'done', setup_complete: true, source_online: true });
    }
    if (pathname === '/api/sites') {
      return Response.json({ items: [siteA, siteB], next: null });
    }
    if (pathname === '/api/tags/5') return Response.json(siteA);
    if (pathname === '/api/tags/6') return Response.json(siteB);
    if (pathname === '/api/tags/11') return Response.json(person);
    if (pathname === '/api/tags/9') {
      return Response.json({ id: 9, name: 'Shared', namespace: '', manual_order: false });
    }
    if (pathname === '/api/tags/3') return Response.json(details[3]);
    if (pathname === '/api/sites/5/albums') return Response.json({ items: [albumA], next: null });
    if (pathname === '/api/sites/6/albums') return Response.json({ items: [albumB], next: null });
    if (pathname === '/api/albums/3') return Response.json(albumDetail);
    if (pathname === '/api/albums/4') return Response.json(details[4]);
    if (pathname === '/api/albums') {
      if (searchParams.get('person')) return Response.json({ items: personAlbums, next: null });
      return Response.json({ items: overview, next: null });
    }
    if (/^\/api\/albums\/\d+\/(tags|previews)$/.test(pathname)) {
      if (pathname.endsWith('/previews')) return Response.json({ queued: 0 });
      return Response.json([]);
    }
    if (pathname === '/api/media') {
      if (searchParams.get('gallery') === '3') {
        if (searchParams.get('cursor') === 'more') {
          return Response.json({ items: [photoA2], next: null });
        }
        return Response.json({ items: [photoA], next: 'more' });
      }
      if (searchParams.get('gallery') === '4') return Response.json({ items: [photoB], next: null });
      return Response.json({ items: [photoA, photoB], next: null });
    }
    throw Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetch);
  return requests;
}

const button = (name) => screen.getByRole('button', { name, exact: true });
const mediaRequests = (requests) => requests.filter((entry) => entry.pathname === '/api/media');
const lastParams = (entry) => Object.fromEntries(entry.searchParams);

test('global album overview opens each album at its concrete id and keeps them separate', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/albums', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Albums', exact: true });
  const cards = await screen.findAllByRole('button', { name: /Open Summer/ });
  expect(cards).toHaveLength(2);
  const cardA = cards.find((card) => within(card).queryByText('Site A'));
  const cardB = cards.find((card) => within(card).queryByText('Site B'));
  expect(within(cardA).getByRole('img', { name: '2 photos', exact: true })).toBeTruthy();
  expect(within(cardB).getByRole('img', { name: '1 photo', exact: true })).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/media')).toBe(false);

  await user.click(cardB);
  await screen.findByRole('heading', { name: 'Summer B', exact: true });
  expect(location.pathname).toBe('/albums/4');
  expect(await screen.findByRole('button', { name: 'Open b.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '4' });
  await waitFor(() => expect(requests.some((entry) => entry.pathname === '/api/albums/4/previews')).toBe(true));

  history.back();
  await screen.findByRole('heading', { name: 'Albums', exact: true });
  expect(screen.getAllByRole('button', { name: /Open Summer/ })).toHaveLength(2);
  history.forward();
  await screen.findByRole('button', { name: 'Open b.jpg', exact: true });
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '4' });
});

test('person profile lists resolved albums and navigates to each concrete album route', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/people/11', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Person B', exact: true });
  const cards = await screen.findAllByRole('button', { name: /Open Summer/ });
  expect(cards).toHaveLength(2);
  const cardB = cards.find((card) => within(card).queryByText('Site B'));
  expect(cardB).toBeTruthy();

  await user.click(cardB);
  await screen.findByRole('heading', { name: 'Summer B', exact: true });
  expect(location.pathname).toBe('/albums/4');
  expect(await screen.findByRole('button', { name: 'Open b.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '4' });

  history.back();
  await screen.findByRole('heading', { name: 'Person B', exact: true });
  const cardA = (await screen.findAllByRole('button', { name: /Open Summer/ })).find((card) =>
    within(card).queryByText('Site A')
  );
  await user.click(cardA);
  await screen.findByRole('heading', { name: 'Summer A', exact: true });
  expect(location.pathname).toBe('/albums/3');
  expect(await screen.findByRole('button', { name: 'Open a.jpg', exact: true })).toBeTruthy();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3' });
});

test('old site-scoped album URLs redirect to the concrete album route and keep filters', async () => {
  mockApp();
  navigate('/sites/5/albums/3?q=a', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer A', exact: true });
  await waitFor(() => expect(location.pathname).toBe('/albums/3'));
  expect(location.search).toBe('?q=a');
  expect(await screen.findByRole('button', { name: 'Open a.jpg', exact: true })).toBeTruthy();
});

test('album detail route loads the concrete album and marks Albums in the sidebar', async () => {
  const requests = mockApp();
  navigate('/albums/3', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer A', exact: true });
  await screen.findByRole('button', { name: 'Open a.jpg', exact: true });
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(true);
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3' });
  await waitFor(() => expect(requests.some((entry) => entry.pathname === '/api/albums/3/previews')).toBe(true));

  const library = screen.getByRole('navigation', { name: 'Library' });
  const navButton = (name) => within(library).getByRole('button', { name, exact: true });
  expect(navButton('Albums').getAttribute('aria-current')).toBe('page');
  expect(navButton('Sites').getAttribute('aria-current')).toBeNull();

  navigate('/sites/5', { replace: true });
  await screen.findByRole('heading', { name: 'Site A', exact: true });
  expect(navButton('Sites').getAttribute('aria-current')).toBe('page');
  expect(navButton('Albums').getAttribute('aria-current')).toBeNull();
});

test('album detail opens the tag editor for the album', async () => {
  mockApp();
  const user = userEvent.setup();
  navigate('/albums/3', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer A', exact: true });
  await user.click(screen.getByRole('button', { name: 'Edit tag', exact: true }));
  const dialog = await screen.findByRole('dialog', { name: 'Summer A' });
  expect(within(dialog).getByLabelText('Description')).toBeTruthy();
  expect(within(dialog).getByRole('button', { name: 'Save description' })).toBeTruthy();
});

test('album filters keep cursor pagination without a site parameter', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/albums/3?q=a&sort=name_desc&tags=9', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer A', exact: true });
  await screen.findByRole('button', { name: 'Open a.jpg', exact: true });
  expect(lastParams(mediaRequests(requests)[0])).toEqual({
    gallery: '3',
    q: 'a',
    sort: 'name_desc',
    tags: '9'
  });

  await user.click(button('Load more'));
  await screen.findByRole('button', { name: 'Open a2.jpg', exact: true });
  const requestsToMedia = mediaRequests(requests);
  expect(requestsToMedia).toHaveLength(2);
  expect(lastParams(requestsToMedia[1])).toEqual({
    gallery: '3',
    q: 'a',
    sort: 'name_desc',
    tags: '9',
    cursor: 'more'
  });
  expect(screen.queryByRole('button', { name: 'Open b.jpg', exact: true })).toBeNull();
});
